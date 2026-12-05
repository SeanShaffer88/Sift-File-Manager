// Archives as folders.
//
// Supported inputs:
//   zip            -> central directory (stored + deflate entries)
//   tar            -> ustar headers, including pax path overrides and
//                     GNU long names
//   tar.gz / tgz   -> gzip stream (node:zlib) around a tar
//
// And one output:
//   zip            -> createZip writes local headers + central directory
//                     with deflate bodies and hand-rolled CRC32s, so the
//                     result round-trips through listArchive / readEntry
//                     and through any other zip reader.
//
// Everything is local, synchronous, and dependency-free (Node built-ins
// only): an archive is just bytes on disk, and treating one as a folder
// should never need a native unpacker or a network fetch. Entry names
// are never trusted — an entry that would land outside its destination
// is refused, not sanitised into a different file.
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';

// ---------------------------------------------------------------- helpers

export function isArchive(name) {
  const n = String(name || '').toLowerCase();
  return n.endsWith('.zip') || n.endsWith('.tar') || n.endsWith('.tar.gz') || n.endsWith('.tgz');
}

function formatOf(absPath) {
  const n = String(absPath || '').toLowerCase();
  if (n.endsWith('.zip')) return 'zip';
  if (n.endsWith('.tar')) return 'tar';
  if (n.endsWith('.tar.gz') || n.endsWith('.tgz')) return 'tar.gz';
  throw new Error(`unsupported archive format: ${path.basename(String(absPath || ''))} (expected .zip, .tar, .tar.gz, or .tgz)`);
}

function readArchiveBuffer(absPath) {
  let st;
  try {
    st = fs.statSync(absPath);
  } catch {
    throw new Error(`archive not found: ${absPath}`);
  }
  if (!st.isFile()) throw new Error(`not a file: ${absPath}`);
  return fs.readFileSync(absPath);
}

/** An entry name is usable only as a plain relative path: no absolutes, no `..`. */
function assertSafeEntryName(entryName) {
  const name = String(entryName || '');
  if (!name) throw new Error('archive entry name is empty');
  if (path.isAbsolute(name) || /^[a-zA-Z]:[\\/]/.test(name) || name.startsWith('\\\\')) {
    throw new Error(`refusing archive entry with path traversal: ${entryName}`);
  }
  const parts = name.split(/[\\/]+/);
  if (parts.includes('..')) {
    throw new Error(`refusing archive entry with path traversal: ${entryName}`);
  }
  return name;
}

function normaliseEntryName(entryName) {
  // Archive names are forward-slash paths; tolerate a leading ./ only.
  let name = String(entryName || '').replace(/\\/g, '/');
  while (name.startsWith('./')) name = name.slice(2);
  return name;
}

// ------------------------------------------------------------------ crc32
// CRC-32 (ISO 3309, the zip polynomial), table-driven. Written out here
// because node:zlib exposes deflate but no checksum helper.
const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

export function crc32(buf) {
  let crc = 0xffffffff;
  for (let i = 0; i < buf.length; i++) crc = CRC_TABLE[(crc ^ buf[i]) & 0xff] ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

// --------------------------------------------------------------- dos time
// Zip stores local time in two packed 16-bit fields, two-second grain,
// nothing before 1980. We read and write it as UTC so a timestamp
// round-trips unchanged regardless of the host timezone.
function dosFromDate(date) {
  const d = date instanceof Date && !Number.isNaN(date.getTime()) ? date : new Date(0);
  const year = Math.min(2107, Math.max(1980, d.getUTCFullYear()));
  const dosTime = (d.getUTCHours() << 11) | (d.getUTCMinutes() << 5) | (d.getUTCSeconds() >> 1);
  const dosDate = ((year - 1980) << 9) | ((d.getUTCMonth() + 1) << 5) | d.getUTCDate();
  return { dosTime, dosDate };
}

function dateFromDos(dosTime, dosDate) {
  if (!dosDate) return null;
  const year = ((dosDate >> 9) & 0x7f) + 1980;
  const month = ((dosDate >> 5) & 0x0f) - 1;
  const day = dosDate & 0x1f;
  const hour = (dosTime >> 11) & 0x1f;
  const minute = (dosTime >> 5) & 0x3f;
  const second = (dosTime & 0x1f) * 2;
  return Date.UTC(year, month, day, hour, minute, second);
}

// -------------------------------------------------------------------- zip
function parseZip(buf) {
  // End of central directory: scan backwards for signature 0x06054b50,
  // allowing a trailing comment of up to 64 KiB.
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 66_000); i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error('not a zip archive: no end of central directory');
  const count = buf.readUInt16LE(eocd + 10);
  if (count === 0xffff) throw new Error('unsupported zip archive: zip64 is not supported');
  let off = buf.readUInt32LE(eocd + 16);
  if (off === 0xffffffff) throw new Error('unsupported zip archive: zip64 is not supported');
  const entries = [];
  for (let n = 0; n < count; n++) {
    if (off + 46 > buf.length || buf.readUInt32LE(off) !== 0x02014b50) {
      throw new Error('corrupt zip archive: bad central directory entry');
    }
    const flags = buf.readUInt16LE(off + 8);
    const method = buf.readUInt16LE(off + 10);
    const dosTime = buf.readUInt16LE(off + 12);
    const dosDate = buf.readUInt16LE(off + 14);
    const compressedSize = buf.readUInt32LE(off + 20);
    const size = buf.readUInt32LE(off + 24);
    const nameLen = buf.readUInt16LE(off + 28);
    const extraLen = buf.readUInt16LE(off + 30);
    const commentLen = buf.readUInt16LE(off + 32);
    const localOff = buf.readUInt32LE(off + 42);
    if (compressedSize === 0xffffffff || size === 0xffffffff || localOff === 0xffffffff) {
      throw new Error('unsupported zip archive: zip64 is not supported');
    }
    const name = buf.subarray(off + 46, off + 46 + nameLen).toString('utf8');
    entries.push({
      name,
      dir: name.endsWith('/') || name.endsWith('\\'),
      size,
      compressed_size: compressedSize,
      mtime: dateFromDos(dosTime, dosDate),
      _method: method,
      _flags: flags,
      _localOff: localOff,
      _compressedSize: compressedSize,
    });
    off += 46 + nameLen + extraLen + commentLen;
  }
  return entries;
}

function readZipEntry(buf, entry) {
  if (entry._flags & 1) throw new Error(`unsupported zip entry (encrypted): ${entry.name}`);
  const localOff = entry._localOff;
  if (localOff + 30 > buf.length || buf.readUInt32LE(localOff) !== 0x04034b50) {
    throw new Error(`corrupt zip archive: bad local header for ${entry.name}`);
  }
  const nameLen = buf.readUInt16LE(localOff + 26);
  const extraLen = buf.readUInt16LE(localOff + 28);
  const dataStart = localOff + 30 + nameLen + extraLen;
  const data = buf.subarray(dataStart, dataStart + entry._compressedSize);
  if (data.length !== entry._compressedSize) throw new Error(`corrupt zip archive: truncated entry ${entry.name}`);
  if (entry._method === 0) return Buffer.from(data);
  if (entry._method === 8) {
    try {
      return zlib.inflateRawSync(data);
    } catch (e) {
      throw new Error(`cannot inflate zip entry ${entry.name}: ${e.message}`);
    }
  }
  throw new Error(`unsupported zip compression method ${entry._method} for entry: ${entry.name}`);
}

// -------------------------------------------------------------------- tar
function parseOctal(field) {
  const s = field.toString('ascii').replace(/\0/g, ' ').trim();
  if (!s) return 0;
  const n = parseInt(s, 8);
  if (Number.isNaN(n)) throw new Error(`corrupt tar archive: bad octal field "${s}"`);
  return n;
}

function parseTarSize(field) {
  // GNU base-256 encoding for sizes that do not fit the octal field.
  if (field[0] & 0x80) {
    let n = field[0] & 0x7f;
    for (let i = 1; i < field.length; i++) n = n * 256 + field[i];
    return n;
  }
  return parseOctal(field);
}

function isZeroBlock(buf, off) {
  for (let i = off; i < off + 512; i++) if (buf[i] !== 0) return false;
  return true;
}

function parsePax(data) {
  // Records are "<len> <key>=<value>\n", len counting its own digits.
  const out = {};
  const text = data.toString('utf8');
  let i = 0;
  while (i < text.length) {
    const space = text.indexOf(' ', i);
    if (space < 0) break;
    const len = parseInt(text.slice(i, space), 10);
    if (!len || Number.isNaN(len)) break;
    const record = text.slice(space + 1, i + len - 1);
    const eq = record.indexOf('=');
    if (eq > 0) out[record.slice(0, eq)] = record.slice(eq + 1);
    i += len;
  }
  return out;
}

function parseTar(buf) {
  const entries = [];
  let off = 0;
  let pendingLongName = null;
  let pendingPax = null;
  while (off + 512 <= buf.length) {
    if (isZeroBlock(buf, off)) break; // end-of-archive marker
    const header = buf.subarray(off, off + 512);
    // Verify the header checksum: the field itself counts as spaces.
    const storedChecksum = parseOctal(header.subarray(148, 156));
    let sum = 0;
    for (let i = 0; i < 512; i++) sum += i >= 148 && i < 156 ? 0x20 : header[i];
    if (storedChecksum && sum !== storedChecksum) throw new Error('corrupt tar archive: bad header checksum');
    const rawName = header.subarray(0, 100).toString('utf8').replace(/\0.*$/s, '');
    const size = parseTarSize(header.subarray(124, 136));
    const mtimeSec = parseOctal(header.subarray(136, 148));
    const type = String.fromCharCode(header[156] || 0x30);
    const magic = header.subarray(257, 263).toString('ascii').replace(/\0.*$/s, '');
    const prefix = magic.startsWith('ustar') ? header.subarray(345, 500).toString('utf8').replace(/\0.*$/s, '') : '';
    const dataOff = off + 512;
    if (dataOff + size > buf.length) throw new Error('corrupt tar archive: truncated entry data');
    const data = buf.subarray(dataOff, dataOff + size);

    if (type === 'L') {
      // GNU long name: this entry's data names the next one.
      pendingLongName = data.toString('utf8').replace(/\0.*$/s, '');
    } else if (type === 'x' || type === 'g') {
      // pax extended header: applies to the next entry ('g' is global;
      // the fields we care about mean the same thing in both).
      pendingPax = parsePax(data);
    } else {
      let name = pendingLongName || (prefix ? `${prefix}/${rawName}` : rawName);
      let entrySize = size;
      let mtime = mtimeSec * 1000;
      if (pendingPax) {
        if (pendingPax.path) name = pendingPax.path;
        if (pendingPax.size != null && pendingPax.size !== '') entrySize = Number(pendingPax.size);
        if (pendingPax.mtime != null && pendingPax.mtime !== '') mtime = Math.round(Number(pendingPax.mtime) * 1000);
      }
      const dir = type === '5' || name.endsWith('/');
      entries.push({
        name,
        dir,
        size: dir ? 0 : entrySize,
        // A tar entry is stored whole; inside a gzip stream there is no
        // per-entry compressed size to report, so this mirrors `size`.
        compressed_size: dir ? 0 : entrySize,
        mtime: mtime || null,
        _dataOff: dataOff,
        _size: entrySize,
      });
      pendingLongName = null;
      pendingPax = null;
    }
    off = dataOff + Math.ceil(size / 512) * 512;
  }
  return entries;
}

function parseArchive(absPath) {
  const format = formatOf(absPath);
  const raw = readArchiveBuffer(absPath);
  let buf = raw;
  if (format === 'tar.gz') {
    try {
      buf = zlib.gunzipSync(raw);
    } catch (e) {
      throw new Error(`cannot gunzip archive ${path.basename(absPath)}: ${e.message}`);
    }
  }
  const entries = format === 'zip' ? parseZip(buf) : parseTar(buf);
  return { format, buf, entries };
}

function findEntry(entries, entryName) {
  const wanted = normaliseEntryName(entryName);
  const entry = entries.find((e) => normaliseEntryName(e.name) === wanted);
  if (!entry) throw new Error(`entry not found in archive: ${entryName}`);
  return entry;
}

function publicEntry(e) {
  return { name: e.name, dir: e.dir, size: e.size, compressed_size: e.compressed_size, mtime: e.mtime };
}

// ----------------------------------------------------------------- public

/**
 * List an archive as if it were a folder. Returns
 *   { format: 'zip' | 'tar' | 'tar.gz',
 *     entries: [{ name, dir, size, compressed_size, mtime }] }
 * where `mtime` is milliseconds since the epoch (or null when the
 * archive records none), matching the rest of the codebase.
 */
export function listArchive(absPath) {
  const { format, entries } = parseArchive(absPath);
  return { format, entries: entries.map(publicEntry) };
}

/** Read one entry's bytes. Directories have no bytes and are refused. */
export function readEntry(absPath, entryName) {
  assertSafeEntryName(entryName);
  const { format, buf, entries } = parseArchive(absPath);
  const entry = findEntry(entries, entryName);
  if (entry.dir) throw new Error(`archive entry is a directory: ${entryName}`);
  if (format === 'zip') return readZipEntry(buf, entry);
  return Buffer.from(buf.subarray(entry._dataOff, entry._dataOff + entry._size));
}

/**
 * Write one entry to disk. `destAbs` names the output file; when it is
 * an existing directory the entry lands inside it under its own name.
 * Entry names carrying `..`, an absolute path, or a drive prefix are
 * refused outright, and a directory destination is re-checked after the
 * join so the result can never escape it. Returns the path written.
 */
export function extractEntry(absPath, entryName, destAbs) {
  assertSafeEntryName(entryName);
  const { format, buf, entries } = parseArchive(absPath);
  const entry = findEntry(entries, entryName);

  let dest = path.resolve(String(destAbs));
  let st = null;
  try {
    st = fs.statSync(dest);
  } catch {
    /* a not-yet-existing file path is the normal case */
  }
  if (st?.isDirectory()) {
    const joined = path.resolve(dest, normaliseEntryName(entryName));
    const rel = path.relative(dest, joined);
    if (rel.startsWith('..') || path.isAbsolute(rel)) {
      throw new Error(`refusing archive entry with path traversal: ${entryName}`);
    }
    dest = joined;
  }

  if (entry.dir) {
    fs.mkdirSync(dest, { recursive: true });
    return dest;
  }
  const body = format === 'zip' ? readZipEntry(buf, entry) : Buffer.from(buf.subarray(entry._dataOff, entry._dataOff + entry._size));
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  fs.writeFileSync(dest, body);
  return dest;
}

// -------------------------------------------------------------- createZip
function collectSources(sources) {
  // Each file source is stored under its base name; each folder source
  // is stored under its own name, contents recursive, so unzipping
  // reproduces the folder the caller pointed at.
  const out = [];
  const seen = new Set();
  const add = (arcName, abs, st) => {
    const name = arcName.replace(/\\/g, '/');
    if (seen.has(name)) throw new Error(`duplicate entry name in zip: ${name}`);
    seen.add(name);
    out.push({ name, abs, st });
  };
  const walk = (absDir, arcDir) => {
    const names = fs.readdirSync(absDir).sort();
    for (const name of names) {
      const abs = path.join(absDir, name);
      // Looked at, not through: a link in the folder is left out of the zip.
      // Followed, a link that points outside the folder Sift manages would put
      // what it points at into an archive inside it.
      const st = fs.lstatSync(abs);
      const arc = `${arcDir}/${name}`;
      if (st.isDirectory()) {
        add(`${arc}/`, abs, st);
        walk(abs, arc);
      } else if (st.isFile()) {
        add(arc, abs, st);
      }
    }
  };
  for (const src of sources) {
    let st;
    try {
      st = fs.lstatSync(src);
    } catch {
      throw new Error(`cannot zip missing source: ${src}`);
    }
    const base = path.basename(src);
    if (st.isDirectory()) {
      add(`${base}/`, src, st);
      walk(src, base);
    } else if (st.isFile()) {
      add(base, src, st);
    } else {
      throw new Error(`cannot zip non-file source: ${src}`);
    }
  }
  return out;
}

/**
 * Create a zip from files and/or folders (recursively) at `destZip`.
 * Files are deflated; directory entries are stored empty. Returns the
 * destination path.
 */
export function createZip(sources, destZip) {
  const list = Array.isArray(sources) ? sources : [sources];
  if (!list.length) throw new Error('createZip needs at least one source');
  const items = collectSources(list);
  const chunks = [];
  const central = [];
  let offset = 0;
  for (const item of items) {
    const isDir = item.name.endsWith('/');
    const body = isDir ? Buffer.alloc(0) : fs.readFileSync(item.abs);
    const compressed = isDir ? body : zlib.deflateRawSync(body, { level: 6 });
    const method = isDir ? 0 : 8;
    const crc = crc32(body);
    const { dosTime, dosDate } = dosFromDate(item.st.mtime);
    const nameBuf = Buffer.from(item.name, 'utf8');

    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4); // version needed
    local.writeUInt16LE(0x0800, 6); // UTF-8 names
    local.writeUInt16LE(method, 8);
    local.writeUInt16LE(dosTime, 10);
    local.writeUInt16LE(dosDate, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(compressed.length, 18);
    local.writeUInt32LE(body.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    local.writeUInt16LE(0, 28);
    chunks.push(local, nameBuf, compressed);

    const entry = Buffer.alloc(46);
    entry.writeUInt32LE(0x02014b50, 0);
    entry.writeUInt16LE(20, 4); // version made by
    entry.writeUInt16LE(20, 6); // version needed
    entry.writeUInt16LE(0x0800, 8);
    entry.writeUInt16LE(method, 10);
    entry.writeUInt16LE(dosTime, 12);
    entry.writeUInt16LE(dosDate, 14);
    entry.writeUInt32LE(crc, 16);
    entry.writeUInt32LE(compressed.length, 20);
    entry.writeUInt32LE(body.length, 24);
    entry.writeUInt16LE(nameBuf.length, 28);
    // External attributes: unix mode in the high half, plus the
    // MS-DOS directory bit for folders.
    const mode = (item.st.mode & 0o7777) | (isDir ? 0o040000 : 0o100000);
    entry.writeUInt32LE(((mode << 16) | (isDir ? 0x10 : 0)) >>> 0, 38);
    entry.writeUInt32LE(offset, 42);
    central.push(entry, nameBuf);

    offset += local.length + nameBuf.length + compressed.length;
  }
  const cdStart = offset;
  const cdSize = central.reduce((n, b) => n + b.length, 0);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(items.length, 8);
  eocd.writeUInt16LE(items.length, 10);
  eocd.writeUInt32LE(cdSize, 12);
  eocd.writeUInt32LE(cdStart, 16);

  const dest = path.resolve(String(destZip));
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  fs.writeFileSync(dest, Buffer.concat([...chunks, ...central, eocd]));
  return dest;
}

// ----------------------------------------------------------------- tar out
// A tar (POSIX ustar), plain or gzipped: the other archive Sift makes. A name
// longer than the header's 100 bytes is carried in a pax header before its
// entry, which every tar since 2001 reads, and so does parseTar above.

function octal(value, width) {
  // width - 1 octal digits and a NUL, as ustar asks.
  return `${Math.floor(value).toString(8).padStart(width - 1, '0')}\0`;
}

function tarHeader({ name, size, mtimeMs, mode, type }) {
  const h = Buffer.alloc(512, 0);
  h.write(name, 0, 100, 'utf8');
  h.write(octal(mode & 0o7777, 8), 100, 8, 'ascii');
  h.write(octal(0, 8), 108, 8, 'ascii'); // uid
  h.write(octal(0, 8), 116, 8, 'ascii'); // gid
  h.write(octal(size, 12), 124, 12, 'ascii');
  h.write(octal(Math.max(0, mtimeMs / 1000), 12), 136, 12, 'ascii');
  h.write('        ', 148, 8, 'ascii'); // the checksum counts itself as spaces
  h.write(type, 156, 1, 'ascii');
  h.write('ustar\u000000', 257, 8, 'latin1');
  let sum = 0;
  for (const b of h) sum += b;
  h.write(`${sum.toString(8).padStart(6, '0')}\0 `, 148, 8, 'ascii');
  return h;
}

/** A pax record: "<length> <key>=<value>\n", the length counting itself. */
function paxRecord(key, value) {
  const body = ` ${key}=${value}\n`;
  let len = Buffer.byteLength(body) + 1;
  while (String(len).length + Buffer.byteLength(body) !== len) len = String(len).length + Buffer.byteLength(body);
  return `${len}${body}`;
}

const pad512 = (n) => Buffer.alloc((512 - (n % 512)) % 512, 0);

/**
 * Write `sources` (files and folders, folders whole) as a tar at `dest`;
 * gzipped when `gzip`. Links are left out, as in a ZIP.
 */
export function createTar(sources, dest, { gzip = false } = {}) {
  const list = Array.isArray(sources) ? sources : [sources];
  if (!list.length) throw new Error('createTar needs at least one source');
  const items = collectSources(list);
  const parts = [];
  for (const item of items) {
    const isDir = item.name.endsWith('/');
    const body = isDir ? Buffer.alloc(0) : fs.readFileSync(item.abs);
    const st = item.st || fs.lstatSync(item.abs);
    let name = item.name;
    if (Buffer.byteLength(name) > 100) {
      const pax = Buffer.from(paxRecord('path', name), 'utf8');
      parts.push(tarHeader({ name: 'PaxHeader', size: pax.length, mtimeMs: st.mtimeMs, mode: 0o644, type: 'x' }), pax, pad512(pax.length));
      name = name.slice(0, 99);
    }
    parts.push(tarHeader({ name, size: body.length, mtimeMs: st.mtimeMs, mode: isDir ? 0o755 : 0o644, type: isDir ? '5' : '0' }), body, pad512(body.length));
  }
  parts.push(Buffer.alloc(1024, 0)); // two empty blocks end the archive
  const tar = Buffer.concat(parts);
  const out = path.resolve(String(dest));
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, gzip ? zlib.gzipSync(tar, { level: 6 }) : tar, { flag: 'wx' });
  return out;
}

/** The kind of archive a name asks for: 'zip', 'tar' or 'tar.gz', or null. */
export function archiveKindOf(name) {
  const n = String(name).toLowerCase();
  if (n.endsWith('.zip')) return 'zip';
  if (n.endsWith('.tar.gz') || n.endsWith('.tgz')) return 'tar.gz';
  if (n.endsWith('.tar')) return 'tar';
  return null;
}
