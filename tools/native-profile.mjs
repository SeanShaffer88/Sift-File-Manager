// Emit the metadata snapshot the native shell reads: one binary profile holding a
// directory's entries plus the folder colours, tag definitions and tag
// assignments from the engine's database.
//
// The native shell lists directories itself (native/nodeps/fs). What it cannot
// read yet is this database, so the profile is how tags and colours reach it:
//   sift.exe --profile native/build/profile.bin C:\some\folder
//
// Why a file and not the API: the native shell must not need a server to draw its
// first frame. A length-prefixed binary blob is ~80 lines to write and a strict
// decoder to read (native/nodeps/core/src/profile.rs), with no JSON parser.
//
// Format (little-endian, sectioned so unknown sections can be skipped):
//
//   header: "SIFTNAT1" (8 bytes), u32 version, u32 section_count
//   section: u32 type, u32 byte_len, payload…
//
//   type 1 ROOT      pstr root
//   type 2 ENTRY     repeated: pstr name, u8 kind, u8 flags, u16 pad,
//                              i64 size, i64 mtime, pstr rel
//   type 3 COLOR     repeated: pstr path_key, u8 r, u8 g, u8 b, u8 tint
//   type 4 TAGDEF    repeated: pstr path, u8 r, u8 g, u8 b, u8 pad, u32 id
//   type 5 ASSIGN    repeated: pstr path_key, u32 n, u32 tag_id[n]
//
// pstr = u32 byte length, then that many UTF-8 bytes (no terminator).
//
// `node tools/native-profile.mjs --out native/build/profile.bin` regenerates it,
// and `--dump` prints it back as JSON so the tests can compare this encoding
// against the same database the web shell reads.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { openDb, folderColorFor, tagsForPath, normKey } from '../server/lib/db.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT_DIR = path.join(HERE, '..');

export const KINDS = { dir: 1, file: 2, code: 3, doc: 4, rich: 5, image: 6, archive: 7, other: 8 };
const EXT_KIND = [
  [['js', 'mjs', 'cjs', 'ts', 'tsx', 'jsx', 'rs', 'go', 'py', 'rb', 'java', 'kt', 'c', 'h', 'cpp', 'hpp', 'cs', 'php', 'swift', 'lua', 'sh', 'zsh', 'sql', 'css', 'scss', 'toml', 'yaml', 'yml', 'ini', 'cfg', 'conf'], 'code'],
  [['md', 'markdown', 'txt', 'rst', 'org', 'tex', 'log', 'csv', 'tsv', 'json', 'jsonl', 'ndjson'], 'doc'],
  [['pdf', 'docx', 'xlsx', 'pptx', 'odt', 'epub', 'html', 'htm', 'xhtml', 'ipynb'], 'rich'],
  [['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp', 'ico', 'avif'], 'image'],
  [['zip', 'tar', 'gz', 'bz2', 'xz', '7z', 'rar', 'zst'], 'archive'],
];
const KIND_OF = new Map();
for (const [exts, kind] of EXT_KIND) for (const e of exts) KIND_OF.set(e, KINDS[kind]);

/**
 * Every extension the engine classifies, as `ext=kind` lines, sorted.
 *
 * The native shell classifies files itself now, in Rust, so there are two copies
 * of this table. `native/tests/fixtures/kinds.expect` is this text; `npm test`
 * fails if the table changes without the file, and the Rust tests fail if their
 * classifier disagrees with the file. Neither side can drift quietly.
 */
export function kindTable() {
  const name = Object.fromEntries(Object.entries(KINDS).map(([k, v]) => [v, k]));
  const lines = [...KIND_OF.entries()].map(([ext, kind]) => `${ext}=${name[kind]}`).sort();
  return lines.join('\n') + '\n';
}

export function kindOf(name, isDir) {
  if (isDir) return KINDS.dir;
  const ext = path.extname(name).slice(1).toLowerCase();
  return KIND_OF.get(ext) ?? KINDS.file;
}

const hex = (s) => {
  const m = /^#?([0-9a-f]{6})$/i.exec(String(s || '').trim());
  if (!m) return [0x8b, 0x93, 0xff];
  const n = parseInt(m[1], 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
};

class Writer {
  constructor() {
    this.parts = [];
    this.len = 0;
  }
  raw(buf) {
    this.parts.push(buf);
    this.len += buf.length;
  }
  u8(v) {
    const b = Buffer.alloc(1);
    b.writeUInt8(v & 255, 0);
    this.raw(b);
  }
  u16(v) {
    const b = Buffer.alloc(2);
    b.writeUInt16LE(v & 0xffff, 0);
    this.raw(b);
  }
  u32(v) {
    const b = Buffer.alloc(4);
    b.writeUInt32LE(v >>> 0, 0);
    this.raw(b);
  }
  i64(v) {
    const b = Buffer.alloc(8);
    // Sizes and mtimes fit comfortably in a double; splitting avoids depending on
    // BigInt endianness helpers and keeps the writer simple.
    const hi = Math.floor(v / 4294967296);
    const lo = v - hi * 4294967296;
    b.writeUInt32LE(lo >>> 0, 0);
    b.writeInt32LE(hi | 0, 4);
    this.raw(b);
  }
  pstr(s) {
    const bytes = Buffer.from(String(s), 'utf8');
    this.u32(bytes.length);
    this.raw(bytes);
  }
  bytes() {
    return Buffer.concat(this.parts, this.len);
  }
}

function section(type, fill) {
  const w = new Writer();
  fill(w);
  const payload = w.bytes();
  const out = new Writer();
  out.u32(type);
  out.u32(payload.length);
  out.raw(payload);
  return out.bytes();
}

/**
 * Build the profile from the database the web shell uses. A caller may pass its
 * own directory to list, which is how `--dump` and the tests avoid depending on
 * whatever the user last browsed.
 */
export function buildProfile({ dbFile, dir, root, limit = 512 }) {
  const db = openDb(dbFile);
  try {
    // Normalise: a profile with `native/../workspace` in it makes every
    // prefix match depend on how the caller spelled the path.
    const absRoot = path.resolve(root || db.get?.('root') || path.join(ROOT_DIR, 'workspace'));
    const absDir = path.resolve(dir || absRoot);

    // --- entries -----------------------------------------------------------
    let names;
    try {
      names = fs.readdirSync(absDir, { withFileTypes: true });
    } catch (e) {
      throw new Error(`cannot read ${absDir}: ${e.code || e.message}`);
    }
    const entries = [];
    for (const d of names.slice(0, limit)) {
      const abs = path.join(absDir, d.name);
      let size = -1;
      let mtime = 0;
      try {
        const st = fs.lstatSync(abs);
        size = d.isDirectory() ? -1 : st.size;
        mtime = Math.round(st.mtimeMs);
      } catch {
        /* unreadable entry: keep it listed with unknown stats */
      }
      const rel = '/' + path.relative(absRoot, abs).split(path.sep).join('/');
      entries.push({ name: d.name, kind: kindOf(d.name, d.isDirectory()), size, mtime, rel });
    }
    // Folders first, then case-insensitive by name — the same order the web shell
    // defaults to, so the two shells present the same list in the same order.
    entries.sort((a, b) => {
      const ad = a.kind === KINDS.dir ? 0 : 1;
      const bd = b.kind === KINDS.dir ? 0 : 1;
      if (ad !== bd) return ad - bd;
      return a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' });
    });

    // --- colours (resolved exactly as the list resolves them) ---------------
    // `folderColorFor` walks up from the entry and reports the ancestor that
    // actually holds the colour in `matched_path`. Storing the *entry's* path
    // instead collapses "inherited from Clients/Acme" into "owns this colour",
    // which is precisely the distinction the UI needs in order to explain itself.
    const colorSeen = new Set();
    const colors = [];
    for (const e of entries) {
      const c = folderColorFor(db, path.join(absDir, e.name));
      if (!c) continue;
      const key = c.matched_path || path.join(absDir, e.name);
      if (colorSeen.has(key)) continue;
      colorSeen.add(key);
      colors.push({ key, rgb: hex(c.color), tint: c.tint ?? 12 });
    }

    // --- tags ---------------------------------------------------------------
    const tagRows = db.prepare('SELECT id, parent_id, name, color FROM tag ORDER BY id').all();
    const byId = new Map(tagRows.map((t) => [t.id, t]));
    const pathOf = (t) => {
      const parts = [];
      let cur = t;
      for (let i = 0; i < 32 && cur; i++) {
        parts.unshift(cur.name);
        cur = cur.parent_id ? byId.get(cur.parent_id) : null;
      }
      return parts.join('/');
    };
    const tagDefs = tagRows.map((t) => ({ id: t.id, path: pathOf(t), rgb: hex(t.color) }));

    const assigns = [];
    for (const t of tagDefs) {
      const rows = db.prepare('SELECT path_key FROM tag_assign WHERE tag_id = ?').all(t.id);
      for (const r of rows) assigns.push({ key: r.path_key, tag: t.id });
    }

    // --- assemble -----------------------------------------------------------
    const head = new Writer();
    head.raw(Buffer.from('SIFTNAT1', 'ascii'));
    head.u32(1);
    // Keep this in step with the number of section() calls below: the reader uses
    // it to stop, so an undercount silently truncates the tail of the profile.
    head.u32(6);

    return Buffer.concat([
      head.bytes(),
      section(1, (w) => w.pstr(absRoot)),
      section(2, (w) => {
        for (const e of entries) {
          w.pstr(e.name);
          w.u8(e.kind);
          w.u8(0);
          w.u16(0);
          w.i64(e.size);
          w.i64(e.mtime);
          w.pstr(e.rel);
        }
      }),
      section(3, (w) => {
        for (const c of colors) {
          w.pstr(normKey(c.key));
          w.u8(c.rgb[0]);
          w.u8(c.rgb[1]);
          w.u8(c.rgb[2]);
          w.u8(c.tint);
        }
      }),
      section(4, (w) => {
        for (const t of tagDefs) {
          w.pstr(t.path);
          w.u8(t.rgb[0]);
          w.u8(t.rgb[1]);
          w.u8(t.rgb[2]);
          w.u8(0);
          w.u32(t.id);
        }
      }),
      section(5, (w) => {
        // Group by path so the reader can answer "tags on this row" in one pass.
        const grouped = new Map();
        for (const a of assigns) {
          if (!grouped.has(a.key)) grouped.set(a.key, []);
          grouped.get(a.key).push(a.tag);
        }
        for (const [key, ids] of grouped) {
          w.pstr(key);
          w.u32(ids.length);
          for (const id of ids) w.u32(id);
        }
      }),
      section(6, (w) => {
        // The directory being listed, plus each entry's dirness. The root lives in
        // section 1 only — writing it here as well is what made the dump overrun.
        w.pstr(absDir);
        w.u32(entries.length);
        for (const e of entries) w.u32(e.kind === KINDS.dir ? 1 : 0);
      }),
    ]);
  } finally {
    db.close();
  }
}

/** Parse a profile back to JSON. The C reader is validated against this dump. */
export function dumpProfile(buf) {
  if (buf.subarray(0, 8).toString('ascii') !== 'SIFTNAT1') throw new Error('not a SIFTNAT1 profile');
  let off = 8;
  const version = buf.readUInt32LE(off);
  off += 4;
  const count = buf.readUInt32LE(off);
  off += 4;
  const sections = [];
  const out = { version, root: null, dir: null, entries: [], colors: [], tags: [], assigns: [], isDir: {} };
  const pstr = () => {
    const n = buf.readUInt32LE(off);
    off += 4;
    const s = buf.subarray(off, off + n).toString('utf8');
    off += n;
    return s;
  };
  for (let s = 0; s < count; s++) {
    const type = buf.readUInt32LE(off);
    off += 4;
    const len = buf.readUInt32LE(off);
    off += 4;
    const end = off + len;
    sections.push({ type, len });
    if (type === 1) out.root = pstr();
    else if (type === 2) {
      while (off < end) {
        const name = pstr();
        const kind = buf.readUInt8(off);
        off += 1;
        off += 1; // flags
        off += 2; // pad
        const size = Number(buf.readBigInt64LE(off));
        off += 8;
        const mtime = Number(buf.readBigInt64LE(off));
        off += 8;
        const rel = pstr();
        out.entries.push({ name, kind, size, mtime, rel });
      }
    } else if (type === 3) {
      while (off < end) {
        const key = pstr();
        const rgb = [buf.readUInt8(off), buf.readUInt8(off + 1), buf.readUInt8(off + 2)];
        const tint = buf.readUInt8(off + 3);
        off += 4;
        out.colors.push({ key, rgb, tint });
      }
    } else if (type === 4) {
      while (off < end) {
        const p = pstr();
        const rgb = [buf.readUInt8(off), buf.readUInt8(off + 1), buf.readUInt8(off + 2)];
        off += 4;
        const id = buf.readUInt32LE(off);
        off += 4;
        out.tags.push({ id, path: p, rgb });
      }
    } else if (type === 5) {
      while (off < end) {
        const key = pstr();
        const n = buf.readUInt32LE(off);
        off += 4;
        const ids = [];
        for (let i = 0; i < n; i++) {
          ids.push(buf.readUInt32LE(off));
          off += 4;
        }
        out.assigns.push({ key, ids });
      }
    } else if (type === 6) {
      out.dir = pstr();
      const n = buf.readUInt32LE(off);
      off += 4;
      const flags = [];
      for (let i = 0; i < n; i++) {
        flags.push(buf.readUInt32LE(off));
        off += 4;
      }
      out.entryDirFlags = flags;
    }
    off = end;
  }
  return { ...out, sections };
}

/**
 * A line-oriented expectation file. Deliberately not JSON: the Rust side must be
 * able to check the encoding without pulling a parser into the native shell, and
 * the point of the exercise is to prove the *binary* is right, not the JSON.
 */
export function expectText(profile) {
  const lines = [`version|${profile.version}`, `root|${profile.root}`, `dir|${profile.dir}`];
  for (const e of profile.entries) {
    lines.push(`entry|${e.rel}|${e.name}|${e.kind}|${e.size}|${e.mtime}`);
  }
  for (const c of profile.colors) lines.push(`color|${c.key}|${c.rgb.join(',')}|${c.tint}`);
  for (const t of profile.tags) lines.push(`tag|${t.id}|${t.path}|${t.rgb.join(',')}`);
  for (const a of profile.assigns) lines.push(`assign|${a.key}|${a.ids.join(',')}`);
  return lines.join('\n') + '\n';
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const arg = (name, def) => {
    const i = process.argv.indexOf(`--${name}`);
    return i > 0 ? process.argv[i + 1] : def;
  };
  if (process.argv.includes('--kinds')) {
    // `node tools/native-profile.mjs --kinds > native/tests/fixtures/kinds.expect`
    process.stdout.write(kindTable());
    process.exit(0);
  }
  const dbFile = path.resolve(arg('db', path.join(ROOT_DIR, '.siftdata', 'sift.db')));
  const out = arg('out', path.join(ROOT_DIR, 'native', 'build', 'profile.bin'));
  const buf = buildProfile({ dbFile, dir: arg('dir'), root: arg('root') });
  if (process.argv.includes('--dump')) {
    console.log(JSON.stringify(dumpProfile(buf), null, 1));
  } else {
    fs.mkdirSync(path.dirname(out), { recursive: true });
    fs.writeFileSync(out, buf);
    console.error(`wrote ${out} (${buf.length} bytes)`);
    const expect = arg('expect');
    if (expect) {
      fs.writeFileSync(expect, expectText(dumpProfile(buf)));
      console.error(`wrote ${expect}`);
    }
  }
}
