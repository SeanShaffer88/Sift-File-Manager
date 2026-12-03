// The previewer's operations: chunked text reads, hex pages, line diffs,
// highlighted code, guarded text saves, and image save-as copies.
//
// Everything the preview pane and DirectLook do beyond classifying a file
// (preview.mjs) lives here as operations the routes call and the tests use
// without a window or a server. The rules that matter:
//
//   - Nothing reads a whole large file to show a piece of it. Text and hex
//     are read by range, a page at a time.
//   - Editing is guarded, never hopeful: binary files, files over the edit
//     limit, read-only files, and files that changed on disk since they
//     were loaded are all refused, in words, before anything is written.
//   - A save is atomic — a temporary file in the same folder, renamed over
//     the original — so a crash mid-save leaves the old file or the new
//     one, never half of each.
//   - An edited image is a NEW file. The original is never overwritten by
//     the image editor; the page says so, and so does this module's shape:
//     saveImageCopy refuses a name that is already taken.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import crypto from 'node:crypto';

export const TEXT_CHUNK = 64 * 1024; // one chunked text read, bytes
export const EDIT_MAX = 1024 * 1024; // the largest file the editor will open
export const HIGHLIGHT_MAX = 200_000; // characters the tokenizer will colour
export const HEX_ROW = 16; // bytes per hex row
export const HEX_PAGE_ROWS = 512; // rows per hex page (8 KB)
export const DIFF_MAX_LINES = 4000; // per side; past this a diff is a note, not a table
export const COMPARE_MAX = 4 * 1024 * 1024; // bytes read per side when comparing
export const IMAGE_COPY_MAX = 3 * 1024 * 1024; // decoded bytes of an edited image copy

/** True when a buffer looks binary: a NUL in what was read settles it. */
export function looksBinary(buf) {
  return buf.includes(0);
}

async function readRange(absPath, offset, length) {
  const fh = await fsp.open(absPath, 'r');
  try {
    const buf = Buffer.alloc(length);
    const { bytesRead } = await fh.read(buf, 0, length, offset);
    return buf.subarray(0, bytesRead);
  } finally {
    await fh.close();
  }
}

/**
 * One chunk of a text file, by byte offset. The next call starts where this
 * one stopped (`next_offset`), so the pane can append as the reader scrolls
 * or asks for more, and a 40 MB log never crosses the wire whole. A chunk
 * that cuts a multi-byte character in two is repaired by decoding with the
 * cut bytes held back: `next_offset` points at the first byte not decoded.
 */
export async function readTextChunk(absPath, { offset = 0, length = TEXT_CHUNK } = {}) {
  const st = await fsp.stat(absPath);
  if (st.isDirectory()) throw Object.assign(new Error('is a directory'), { status: 400 });
  const off = Math.max(0, Math.min(Math.trunc(offset) || 0, st.size));
  const len = Math.max(1, Math.min(Math.trunc(length) || TEXT_CHUNK, TEXT_CHUNK * 4));
  const buf = await readRange(absPath, off, len);
  const binary = off === 0 ? looksBinary(buf) : false;
  // Hold back a trailing partial UTF-8 sequence so chunks join cleanly.
  let cut = buf.length;
  if (off + buf.length < st.size) {
    let i = buf.length - 1;
    while (i >= 0 && i >= buf.length - 3 && (buf[i] & 0xc0) === 0x80) i--;
    if (i >= 0 && (buf[i] & 0xc0) === 0xc0) {
      const need = (buf[i] & 0xe0) === 0xc0 ? 2 : (buf[i] & 0xf0) === 0xe0 ? 3 : (buf[i] & 0xf8) === 0xf0 ? 4 : 1;
      if (buf.length - i < need) cut = i;
    }
  }
  const text = buf.subarray(0, cut).toString('utf8');
  const next = off + cut;
  return {
    text,
    size: st.size,
    mtime: Math.round(st.mtimeMs),
    offset: off,
    next_offset: next,
    eof: next >= st.size,
    binary,
  };
}

/**
 * One page of a hex view: rows of { offset, bytes: [ints], ascii }. Paged by
 * byte offset like the text chunks, for the same reason — the pane asks for
 * the page it is showing, and no page is larger than HEX_PAGE_ROWS rows.
 */
export async function readHexPage(absPath, { offset = 0, rows = HEX_PAGE_ROWS } = {}) {
  const st = await fsp.stat(absPath);
  if (st.isDirectory()) throw Object.assign(new Error('is a directory'), { status: 400 });
  const rowCount = Math.max(1, Math.min(Math.trunc(rows) || HEX_PAGE_ROWS, HEX_PAGE_ROWS));
  const off = Math.max(0, Math.min(Math.trunc(offset) || 0, st.size));
  const buf = await readRange(absPath, off, rowCount * HEX_ROW);
  const out = [];
  for (let i = 0; i < buf.length; i += HEX_ROW) {
    const slice = buf.subarray(i, i + HEX_ROW);
    out.push({
      offset: off + i,
      bytes: [...slice],
      ascii: [...slice].map((b) => (b >= 0x20 && b < 0x7f ? String.fromCharCode(b) : '·')).join(''),
    });
  }
  const next = off + buf.length;
  return { rows: out, size: st.size, offset: off, next_offset: next, eof: next >= st.size };
}

/**
 * A line-level diff of two texts, as rows the pane draws directly:
 * { type: 'same'|'del'|'add', a: lineNo|null, b: lineNo|null, text }.
 * Longest-common-subsequence over lines, with the work bounded: past
 * DIFF_MAX_LINES on a side, or an LCS table that would be too large, the
 * answer is { too_large: true } and the pane says so instead of hanging.
 */
export function diffLines(aText, bText) {
  const a = String(aText).split('\n');
  const b = String(bText).split('\n');
  if (a.length > DIFF_MAX_LINES || b.length > DIFF_MAX_LINES || a.length * b.length > 4_000_000) {
    return { too_large: true, a_lines: a.length, b_lines: b.length };
  }
  // LCS lengths, one row at a time, kept whole because the walk back needs it.
  const dp = Array.from({ length: a.length + 1 }, () => new Uint32Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
    }
  }
  const rows = [];
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      rows.push({ type: 'same', a: i + 1, b: j + 1, text: a[i] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      rows.push({ type: 'del', a: i + 1, b: null, text: a[i] });
      i++;
    } else {
      rows.push({ type: 'add', a: null, b: j + 1, text: b[j] });
      j++;
    }
  }
  while (i < a.length) rows.push({ type: 'del', a: i + 1, b: null, text: a[i++] });
  while (j < b.length) rows.push({ type: 'add', a: null, b: j + 1, text: b[j++] });
  const changed = rows.filter((r) => r.type !== 'same').length;
  return { rows, changed, a_lines: a.length, b_lines: b.length };
}

async function hashPrefix(absPath, limit) {
  const st = await fsp.stat(absPath);
  const buf = await readRange(absPath, 0, Math.min(st.size, limit));
  return { st, buf, hash: crypto.createHash('sha256').update(buf).digest('hex') };
}

/**
 * Compare two files for the previewer. Text files get a line diff. Anything
 * else is answered honestly: same size or not, and — when both sides are
 * small enough to read — whether the bytes are in fact identical. Two files
 * of the same size are never called "the same" on size alone.
 */
export async function compareFiles(aPath, bPath) {
  const [a, b] = await Promise.all([hashPrefix(aPath, COMPARE_MAX), hashPrefix(bPath, COMPARE_MAX)]);
  const base = {
    a: { name: path.basename(aPath), size: a.st.size, mtime: Math.round(a.st.mtimeMs) },
    b: { name: path.basename(bPath), size: b.st.size, mtime: Math.round(b.st.mtimeMs) },
  };
  const aText = !looksBinary(a.buf);
  const bText = !looksBinary(b.buf);
  if (aText && bText) {
    const read = async (p, st) => (st.size <= COMPARE_MAX ? (await fsp.readFile(p)).toString('utf8') : null);
    const [ta, tb] = await Promise.all([read(aPath, a.st), read(bPath, b.st)]);
    if (ta === null || tb === null) {
      return { ...base, kind: 'text', too_large: true, note: `text compare reads up to ${COMPARE_MAX} bytes a side` };
    }
    return { ...base, kind: 'text', identical: ta === tb, diff: diffLines(ta, tb) };
  }
  const fullyRead = a.st.size <= COMPARE_MAX && b.st.size <= COMPARE_MAX;
  return {
    ...base,
    kind: 'binary',
    identical: fullyRead ? a.st.size === b.st.size && a.hash === b.hash : null,
    note: fullyRead
      ? a.st.size === b.st.size && a.hash === b.hash
        ? 'binary files, byte for byte the same'
        : 'binary files: no line diff to show'
      : 'binary files, too large to compare byte for byte here: sizes only',
  };
}

// ---------------------------------------------------------------------------
// Syntax highlighting. A small hand-rolled tokenizer, in keeping with the
// no-dependencies rule: comments, strings, numbers and keywords get spans,
// everything else is escaped plain text. It is honest about its reach —
// js/ts, python, rust, go, css, shell and sql have keyword sets; json is
// coloured by shape; anything else comes back escaped and uncoloured, and
// `language: null` says so.

const KEYWORDS = {
  js: 'const let var function return if else for while do switch case break continue new delete typeof instanceof in of class extends super this try catch finally throw async await yield import from export default void null undefined true false',
  py: 'def return if elif else for while break continue class import from as try except finally raise with lambda pass global nonlocal yield async await and or not in is None True False print',
  rs: 'fn let mut pub struct enum impl trait for in if else match return break continue loop while const static type where use mod crate self Self true false move ref unsafe async await dyn box',
  go: 'func var const return if else for range switch case break continue go defer select type struct interface map chan package import nil true false',
  css: '',
  sh: 'if then else fi for while do done case esac function in echo cd export local return break continue set shift trap source',
  sql: 'select from where insert into values update set delete create table drop alter join left right inner outer on group by order limit offset as and or not null primary key',
};
const LANG_BY_EXT = {
  '.js': 'js', '.mjs': 'js', '.cjs': 'js', '.ts': 'js', '.tsx': 'js', '.jsx': 'js',
  '.py': 'py', '.rs': 'rs', '.go': 'go', '.css': 'css', '.scss': 'css',
  '.sh': 'sh', '.zsh': 'sh', '.sql': 'sql', '.json': 'json', '.jsonl': 'json',
};
const COMMENT = {
  js: ['//', '/*'], py: ['#', null], rs: ['//', '/*'], go: ['//', '/*'],
  css: [null, '/*'], sh: ['#', null], sql: ['--', null], json: [null, null],
};

export function escapeHtmlText(s) {
  return String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

/**
 * Colour a piece of code: returns { html, language, truncated } where html
 * is safe to insert (every character of the source is escaped first, spans
 * are the tokenizer's own). Past HIGHLIGHT_MAX characters the input is cut
 * and `truncated` says so.
 */
export function highlightCode(text, name = '') {
  const ext = path.extname(String(name).toLowerCase());
  const lang = LANG_BY_EXT[ext] || null;
  let src = String(text);
  const truncated = src.length > HIGHLIGHT_MAX;
  if (truncated) src = src.slice(0, HIGHLIGHT_MAX);
  if (!lang) return { html: escapeHtmlText(src), language: null, truncated };
  const kw = new Set((KEYWORDS[lang] || '').split(' ').filter(Boolean));
  const [lineComment, blockComment] = COMMENT[lang];
  let out = '';
  let i = 0;
  const push = (cls, s) => {
    out += cls ? `<span class="tok-${cls}">${escapeHtmlText(s)}</span>` : escapeHtmlText(s);
  };
  while (i < src.length) {
    const rest = src.slice(i);
    if (lineComment && rest.startsWith(lineComment)) {
      const end = rest.indexOf('\n');
      const s = end === -1 ? rest : rest.slice(0, end);
      push('com', s);
      i += s.length;
      continue;
    }
    if (blockComment && rest.startsWith(blockComment)) {
      const end = rest.indexOf('*/');
      const s = end === -1 ? rest : rest.slice(0, end + 2);
      push('com', s);
      i += s.length;
      continue;
    }
    const ch = src[i];
    if (ch === '"' || ch === "'" || ch === '`') {
      let j = i + 1;
      while (j < src.length && src[j] !== ch) {
        if (src[j] === '\\') j++;
        if (src[j] === '\n' && ch !== '`') break;
        j++;
      }
      push('str', src.slice(i, Math.min(j + 1, src.length)));
      i = Math.min(j + 1, src.length);
      continue;
    }
    if (/[0-9]/.test(ch) && /^(0x[0-9a-fA-F]+|\d[\d_]*(?:\.\d+)?)/.test(rest)) {
      const s = /^(0x[0-9a-fA-F]+|\d[\d_]*(?:\.\d+)?)/.exec(rest)[0];
      push('num', s);
      i += s.length;
      continue;
    }
    if (/[A-Za-z_$]/.test(ch)) {
      const s = /^[A-Za-z_$][\w$]*/.exec(rest)[0];
      if (lang === 'json') push(s === 'true' || s === 'false' || s === 'null' ? 'kw' : null, s);
      else push(kw.has(s) ? 'kw' : null, s);
      i += s.length;
      continue;
    }
    push(null, ch);
    i++;
  }
  return { html: out, language: lang, truncated };
}

// ---------------------------------------------------------------------------
// Guarded text save.

/**
 * Why a file may not be edited, or null when it may. Checked again at save
 * time (checkEditable + the mtime guard in saveTextFile), because a file
 * can change between opening and saving.
 */
export async function checkEditable(absPath) {
  const st = await fsp.stat(absPath);
  if (st.isDirectory()) return 'it is a folder';
  if (st.size > EDIT_MAX) return `it is larger than the editor's ${EDIT_MAX / 1024 / 1024} MB limit`;
  if ((st.mode & 0o222) === 0) return 'it is read-only';
  const head = await readRange(absPath, 0, Math.min(st.size, 8192));
  if (looksBinary(head)) return 'it looks binary';
  return null;
}

/**
 * Save edited text over its file, atomically: write a temporary file in the
 * same folder, then rename it over the original. Refuses — before writing
 * anything — when the file may not be edited (checkEditable) or when its
 * mtime is not the one the editor loaded (`expectedMtime`), which means it
 * changed on disk in between and saving would silently eat that change.
 */
export async function saveTextFile(absPath, text, { expectedMtime = null } = {}) {
  const why = await checkEditable(absPath);
  if (why) throw Object.assign(new Error(`cannot edit this file: ${why}`), { status: 422 });
  const body = String(text);
  if (Buffer.byteLength(body, 'utf8') > EDIT_MAX) {
    throw Object.assign(new Error(`cannot save: the text is larger than the editor's ${EDIT_MAX / 1024 / 1024} MB limit`), { status: 422 });
  }
  if (expectedMtime !== null) {
    const now = Math.round((await fsp.stat(absPath)).mtimeMs);
    if (now !== expectedMtime) {
      throw Object.assign(new Error('the file changed on disk since it was opened; reload it before saving'), { status: 409 });
    }
  }
  const st = await fsp.stat(absPath);
  const tmp = path.join(path.dirname(absPath), `.sift-edit-${process.pid}-${crypto.randomBytes(4).toString('hex')}.tmp`);
  await fsp.writeFile(tmp, body, 'utf8');
  await fsp.chmod(tmp, st.mode & 0o777).catch(() => {});
  try {
    await fsp.rename(tmp, absPath);
  } catch (e) {
    await fsp.rm(tmp, { force: true }).catch(() => {});
    throw e;
  }
  const after = await fsp.stat(absPath);
  return { size: after.size, mtime: Math.round(after.mtimeMs) };
}

/**
 * Save an edited image as a NEW file beside the original. The bytes arrive
 * from the page's canvas (PNG/JPEG/WebP); the name must be a plain file
 * name with a matching extension, and a name that is taken is refused —
 * never overwritten — so an edit can never destroy the original or anything
 * else that was already there.
 */
export async function saveImageCopy(dirAbs, name, buf) {
  const base = path.basename(String(name || ''));
  const ext = path.extname(base).toLowerCase();
  if (!['.png', '.jpg', '.jpeg', '.webp'].includes(ext)) {
    throw Object.assign(new Error('an edited image can be saved as PNG, JPEG or WebP'), { status: 422 });
  }
  if (!buf || !buf.length) throw Object.assign(new Error('no image bytes arrived'), { status: 400 });
  if (buf.length > IMAGE_COPY_MAX) {
    throw Object.assign(new Error(`the edited image is larger than ${IMAGE_COPY_MAX / 1024 / 1024} MB`), { status: 413 });
  }
  const dest = path.join(dirAbs, base);
  if (fs.existsSync(dest)) {
    throw Object.assign(new Error(`${base} already exists; an edited image is saved as a new file, never over one`), { status: 409 });
  }
  await fsp.writeFile(dest, buf);
  const st = await fsp.stat(dest);
  return { name: base, size: st.size, mtime: Math.round(st.mtimeMs) };
}
