// Text extraction.
//
// Supported inputs (see docs/SEARCH.md for the format table):
//   plain text / source code / markup  -> read directly
//   html / htm                         -> tag strip + entity decode + title
//   md / markdown / rst / org / tex    -> read directly (headings preserved)
//   json / jsonl / ndjson              -> flattened key paths
//   csv / tsv                          -> header-aware row rendering
//   ipynb                              -> cell sources, markdown + code
//   pdf                                -> content-stream text operators
//   docx / xlsx / pptx / odt / epub    -> zip container + xml text nodes
//
// Everything is local and synchronous-ish; the caller runs this inside the
// indexer worker so a malformed document can never take the UI down.
import fs from 'node:fs';
import zlib from 'node:zlib';
import path from 'node:path';
import { extOf } from './util.mjs';

const MAX_BYTES = 12 * 1024 * 1024; // refuse to chew on giants; report instead
const MAX_CHARS = 400_000;

export const EXTRACTORS = {
  '.md': 'markdown',
  '.markdown': 'markdown',
  '.txt': 'plain',
  '.log': 'plain',
  '.rst': 'plain',
  '.org': 'plain',
  '.tex': 'plain',
  '.csv': 'csv',
  '.tsv': 'csv',
  '.json': 'json',
  '.jsonl': 'json',
  '.ndjson': 'json',
  '.html': 'html',
  '.htm': 'html',
  '.xhtml': 'html',
  '.ipynb': 'ipynb',
  '.pdf': 'pdf',
  '.docx': 'ooxml',
  '.xlsx': 'ooxml',
  '.pptx': 'ooxml',
  '.odt': 'ooxml',
  '.epub': 'ooxml',
  '.js': 'code',
  '.mjs': 'code',
  '.cjs': 'code',
  '.ts': 'code',
  '.tsx': 'code',
  '.jsx': 'code',
  '.rs': 'code',
  '.go': 'code',
  '.py': 'code',
  '.rb': 'code',
  '.java': 'code',
  '.kt': 'code',
  '.c': 'code',
  '.h': 'code',
  '.cpp': 'code',
  '.hpp': 'code',
  '.cs': 'code',
  '.php': 'code',
  '.swift': 'code',
  '.lua': 'code',
  '.sh': 'code',
  '.zsh': 'code',
  '.sql': 'code',
  '.css': 'code',
  '.scss': 'code',
  '.toml': 'plain',
  '.yaml': 'plain',
  '.yml': 'plain',
  '.ini': 'plain',
  '.cfg': 'plain',
  '.conf': 'plain',
};

export function canExtract(name) {
  return Object.hasOwn(EXTRACTORS, extOf(name));
}

const ENTITIES = {
  amp: '&',
  lt: '<',
  gt: '>',
  quot: '"',
  apos: "'",
  nbsp: ' ',
  mdash: '—',
  ndash: '–',
  hellip: '…',
  rsquo: '’',
  lsquo: '‘',
  ldquo: '“',
  rdquo: '”',
};

export function decodeEntities(s) {
  return s
    .replace(/&#x([0-9a-f]+);/gi, (_, h) => safeChar(parseInt(h, 16)))
    .replace(/&#(\d+);/g, (_, d) => safeChar(parseInt(d, 10)))
    .replace(/&([a-z]+);/gi, (m, n) => ENTITIES[n.toLowerCase()] ?? m);
}

function safeChar(code) {
  try {
    return String.fromCodePoint(code);
  } catch {
    return '';
  }
}

function readText(file) {
  const st = fs.statSync(file);
  if (st.size > MAX_BYTES) {
    return { ok: false, reason: `too large to index (${(st.size / 1e6).toFixed(1)} MB)`, text: '' };
  }
  return { ok: true, text: fs.readFileSync(file, 'utf8') };
}

// ------------------------------------------------------------------ html
function extractHtml(raw) {
  const title = (raw.match(/<title[^>]*>([\s\S]*?)<\/title>/i) || [])[1];
  const body = raw
    .replace(/<script[\s\S]*?<\/script>/gi, ' ')
    .replace(/<style[\s\S]*?<\/style>/gi, ' ')
    .replace(/<!--[\s\S]*?-->/g, ' ')
    .replace(/<(h[1-6])[^>]*>/gi, '\n\n## ')
    .replace(/<\/(p|div|li|tr|h[1-6]|section|article|blockquote)>/gi, '\n')
    .replace(/<br\s*\/?>/gi, '\n')
    .replace(/<[^>]+>/g, ' ');
  const text = decodeEntities(body)
    .replace(/[ \t\u00a0]+/g, ' ')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
  return { ok: true, text: title ? `${title.trim()}\n\n${text}` : text, headings: title ? [title.trim()] : [] };
}

// ------------------------------------------------------------------- csv
function extractCsv(raw) {
  const lines = raw.split(/\r?\n/).filter((l) => l.trim());
  const header = lines[0] || '';
  const delim = header.includes('\t') ? '\t' : header.includes(';') ? ';' : ',';
  const cols = header.split(delim).map((c) => c.replace(/^"|"$/g, '').trim());
  const out = [`# Table with columns: ${cols.join(', ')}`];
  const limit = Math.min(lines.length, 5000);
  for (let i = 1; i < limit; i++) {
    const cells = lines[i].split(delim).map((c) => c.replace(/^"|"$/g, '').trim());
    const row = cells
      .map((c, j) => `${cols[j] || `col${j + 1}`}: ${c}`)
      .filter((s) => !s.endsWith(': '))
      .join(' | ');
    if (row) out.push(row);
  }
  return { ok: true, text: out.join('\n') };
}

// ------------------------------------------------------------------ json
function extractJson(raw) {
  const out = [];
  const walk = (v, pre, depth) => {
    if (depth > 8 || out.length > 20000) return;
    if (v == null) return;
    if (Array.isArray(v)) {
      v.slice(0, 2000).forEach((item, i) => walk(item, `${pre}[${i}]`, depth + 1));
    } else if (typeof v === 'object') {
      for (const [k, vv] of Object.entries(v)) walk(vv, pre ? `${pre}.${k}` : k, depth + 1);
    } else {
      out.push(`${pre}: ${v}`);
    }
  };
  try {
    const trimmed = raw.trim();
    if (trimmed.startsWith('{') || trimmed.startsWith('[')) {
      walk(JSON.parse(trimmed), '', 0);
      return { ok: true, text: out.join('\n') };
    }
  } catch {
    /* fall through: jsonl or invalid */
  }
  for (const line of raw.split(/\r?\n/)) {
    if (!line.trim()) continue;
    try {
      walk(JSON.parse(line), '', 0);
    } catch {
      out.push(line);
    }
    if (out.length > 20000) break;
  }
  return { ok: true, text: out.join('\n') };
}

// ----------------------------------------------------------------- ipynb
function extractIpynb(raw) {
  let nb;
  try {
    nb = JSON.parse(raw);
  } catch {
    return { ok: false, reason: 'invalid notebook json', text: '' };
  }
  const parts = [];
  const headings = [];
  for (const cell of nb.cells || []) {
    const src = Array.isArray(cell.source) ? cell.source.join('') : String(cell.source || '');
    if (!src.trim()) continue;
    if (cell.cell_type === 'markdown') {
      const h = src.match(/^#{1,6}\s+(.+)$/m);
      if (h) headings.push(h[1].trim());
      parts.push(src);
    } else if (cell.cell_type === 'code') {
      parts.push(`\`\`\`\n${src}\n\`\`\``);
      const outText = (cell.outputs || [])
        .map((o) => (Array.isArray(o.text) ? o.text.join('') : o.text || (o.data && o.data['text/plain']) || ''))
        .filter(Boolean)
        .join('\n');
      if (outText) parts.push(`output:\n${outText}`);
    } else if (cell.cell_type === 'raw') {
      parts.push(src);
    }
  }
  return { ok: true, text: parts.join('\n\n'), headings };
}

// -------------------------------------------------------------------- pdf
/**
 * Minimal PDF text extraction: find stream objects, inflate those with
 * /FlateDecode, then pull strings out of the text-showing operators
 * (Tj, TJ, ', "). Handles hex strings and escaped parens. Not a layout engine —
 * enough to make PDFs searchable, which is the point.
 */
function extractPdf(buf) {
  const chunks = [];
  let pos = 0;
  const s = buf.toString('latin1');
  let objects = 0;
  while (pos < s.length) {
    const start = s.indexOf('stream', pos);
    if (start < 0) break;
    const dictStart = s.lastIndexOf('<<', start);
    const dict = dictStart >= 0 ? s.slice(dictStart, start) : '';
    // skip the CRLF/LF after the keyword
    let dataStart = start + 6;
    if (s[dataStart] === '\r') dataStart++;
    if (s[dataStart] === '\n') dataStart++;
    const end = s.indexOf('endstream', dataStart);
    if (end < 0) break;
    const raw = buf.subarray(dataStart, end);
    pos = end + 9;
    objects++;
    let text = '';
    if (/FlateDecode/.test(dict)) {
      try {
        text = zlib.inflateSync(raw).toString('latin1');
      } catch {
        try {
          text = zlib.inflateRawSync(raw).toString('latin1');
        } catch {
          continue;
        }
      }
    } else if (!/DCTDecode|JPXDecode|CCITTFaxDecode|Image/.test(dict)) {
      text = raw.toString('latin1');
    }
    if (!/BT[\s\S]*ET/.test(text)) {
      // Some malformed-but-readable files omit BT/ET; accept operator hits.
      if (!/\bT[jJ]\b/.test(text)) continue;
    }
    chunks.push(pdfTextOperators(text));
    if (objects > 4000) break;
  }
  const out = chunks.join('\n').replace(/[ \t]+/g, ' ').replace(/\n{3,}/g, '\n\n').trim();
  if (!out) {
    return { ok: false, reason: 'no extractable text layer (scanned image PDF?)', text: '' };
  }
  return { ok: true, text: out };
}

function decodePdfString(t) {
  if (t.startsWith('<')) {
    const hex = t.slice(1, -1).replace(/\s+/g, '');
    let s = '';
    for (let i = 0; i + 1 < hex.length; i += 2) s += String.fromCharCode(parseInt(hex.slice(i, i + 2), 16));
    return s;
  }
  return t
    .slice(1, -1)
    .replace(/\\([nrtbf()\\])/g, (_, c) => ({ n: '\n', r: ' ', t: ' ', b: '', f: '' })[c] ?? c)
    .replace(/\\([0-7]{1,3})/g, (_, o) => String.fromCharCode(parseInt(o, 8)));
}

/**
 * Walk a content stream, honouring the text operators:
 *   Tj / ' / "  -> show a string
 *   TJ          -> show an array; a kern adjustment below -120 marks a word gap
 *   Td / TD / T* / ET / BT -> line break
 * This is what keeps words from being glued together ("desktopfile") while not
 * splitting words that were merely kerned apart.
 */
function pdfTextOperators(stream) {
  const out = [];
  let line = '';
  const TOKEN = /\((?:\\.|[^\\()])*\)|<[0-9A-Fa-f\s]+>|\[|\]|-?\d+\.?\d*|\bT[jJdDmsfLE]\b|\bET\b|\bBT\b|'|"/g;
  const outer = []; // saved outer array state when an inner '[' opens
  let pending = []; // the TJ array currently being collected
  let lastWasKern = false;
  const flushLine = () => {
    const t = line.replace(/\s+/g, ' ').trim();
    if (t) out.push(t);
    line = '';
  };
  const show = (s) => {
    if (!s) return;
    if (lastWasKern && line && !/\s$/.test(line) && !/^\s/.test(s)) line += ' ';
    line += s;
    lastWasKern = false;
  };
  let m;
  while ((m = TOKEN.exec(stream))) {
    const tok = m[0];
    if (tok === '[') {
      outer.push(pending);
      pending = [];
      continue;
    }
    if (tok === ']') {
      // Bracket closed: contents stay in `pending` until TJ consumes them.
      continue;
    }
    if (tok === 'TJ') {
      for (const item of pending) {
        if (typeof item === 'number') {
          // A negative adjustment below ~-120 thousandths pulls the pen far
          // enough that the next string starts a new word.
          if (item <= -120) lastWasKern = true;
        } else show(item);
      }
      pending = [];
      continue;
    }
    if (tok === 'Tj' || tok === "'" || tok === '"') {
      if (tok !== 'Tj') flushLine();
      for (const item of pending) if (typeof item !== 'number') show(item);
      pending = [];
      continue;
    }
    if (tok === 'Td' || tok === 'TD' || tok === 'T*' || tok === 'ET' || tok === 'BT') {
      flushLine();
      lastWasKern = false;
      continue;
    }
    if (tok.startsWith('(') || tok.startsWith('<')) {
      const str = decodePdfString(tok);
      pending.push(str);
      continue;
    }
    if (/^-?\d/.test(tok)) {
      pending.push(Number(tok));
      continue;
    }
  }
  flushLine();
  return out.join(' ');
}

// -------------------------------------------------------------------- zip
/** Read entries from a zip container using the central directory. */
function readZip(buf) {
  const files = new Map();
  // End of central directory: scan backwards for signature 0x06054b50.
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 66_000); i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) return files;
  const count = buf.readUInt16LE(eocd + 10);
  let off = buf.readUInt32LE(eocd + 16);
  for (let n = 0; n < count && off + 46 <= buf.length; n++) {
    if (buf.readUInt32LE(off) !== 0x02014b50) break;
    const method = buf.readUInt16LE(off + 10);
    const compSize = buf.readUInt32LE(off + 20);
    const nameLen = buf.readUInt16LE(off + 28);
    const extraLen = buf.readUInt16LE(off + 30);
    const commentLen = buf.readUInt16LE(off + 32);
    const localOff = buf.readUInt32LE(off + 42);
    const name = buf.subarray(off + 46, off + 46 + nameLen).toString('utf8');
    off += 46 + nameLen + extraLen + commentLen;
    if (buf.readUInt32LE(localOff) !== 0x04034b50) continue;
    const lNameLen = buf.readUInt16LE(localOff + 26);
    const lExtraLen = buf.readUInt16LE(localOff + 28);
    const dataStart = localOff + 30 + lNameLen + lExtraLen;
    const data = buf.subarray(dataStart, dataStart + compSize);
    try {
      let body;
      if (method === 0) body = data;
      else if (method === 8) body = zlib.inflateRawSync(data);
      else continue;
      files.set(name, body);
    } catch {
      /* skip unreadable entry */
    }
    if (files.size > 400) break;
  }
  return files;
}

function xmlText(xml) {
  return decodeEntities(
    xml
      .replace(/<w:p[ >]/g, '\n<w:p ')
      .replace(/<\/w:p>/g, '\n')
      .replace(/<a:p>/g, '\n<a:p>')
      .replace(/<\/a:p>/g, '\n')
      .replace(/<text:p[ >]/g, '\n<text:p ')
      .replace(/<\/text:p>/g, '\n')
      .replace(/<[^>]+>/g, '')
  )
    .replace(/[ \t\u00a0]+/g, ' ')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

function extractOoxml(file, ext) {
  const buf = fs.readFileSync(file);
  const zip = readZip(buf);
  if (!zip.size) return { ok: false, reason: 'not a readable zip container', text: '' };
  const parts = [];
  const headings = [];
  if (ext === '.docx') {
    const doc = zip.get('word/document.xml');
    if (doc) parts.push(xmlText(doc.toString('utf8')));
    for (const [name, body] of zip) {
      if (/^word\/(header|footer)\d*\.xml$/.test(name)) parts.push(xmlText(body.toString('utf8')));
    }
  } else if (ext === '.xlsx') {
    const shared = zip.get('xl/sharedStrings.xml');
    const strings = shared ? [...shared.toString('utf8').matchAll(/<t[^>]*>([\s\S]*?)<\/t>/g)].map((m) => decodeEntities(m[1])) : [];
    if (strings.length) parts.push(strings.join('\n'));
    for (const [name, body] of zip) {
      if (!/^xl\/worksheets\/sheet\d+\.xml$/.test(name)) continue;
      const xml = body.toString('utf8');
      const rows = [];
      for (const row of xml.matchAll(/<row[^>]*>([\s\S]*?)<\/row>/g)) {
        const cells = [];
        for (const c of row[1].matchAll(/<c[^>]*?(?:t="(\w+)")?[^>]*>([\s\S]*?)<\/c>/g)) {
          const v = (c[2].match(/<v>([\s\S]*?)<\/v>/) || [])[1];
          const inline = (c[2].match(/<is>[\s\S]*?<t[^>]*>([\s\S]*?)<\/t>/) || [])[1];
          const val = inline ?? (v != null && c[1] === 's' ? strings[Number(v)] : v);
          if (val != null && val !== '') cells.push(String(val));
        }
        if (cells.length) rows.push(cells.join(' | '));
      }
      parts.push(rows.join('\n'));
    }
  } else if (ext === '.pptx') {
    const slides = [...zip.entries()].filter(([n]) => /^ppt\/slides\/slide\d+\.xml$/.test(n)).sort();
    for (const [name, body] of slides) {
      const t = xmlText(body.toString('utf8'));
      if (t) parts.push(`## ${path.basename(name, '.xml')}\n${t}`);
    }
  } else if (ext === '.odt') {
    const content = zip.get('content.xml');
    if (content) parts.push(xmlText(content.toString('utf8')));
  } else if (ext === '.epub') {
    for (const [name, body] of zip) {
      if (/\.x?html?$/i.test(name)) {
        const r = extractHtml(body.toString('utf8'));
        if (r.text) parts.push(r.text);
      }
    }
  }
  const text = parts.join('\n\n').trim();
  if (!text) return { ok: false, reason: 'container had no text nodes', text: '' };
  return { ok: true, text, headings };
}

// ----------------------------------------------------------------- public
/**
 * Extract searchable text. Returns
 *   { ok, text, reason?, extractor, headings? }
 * Never throws: a bad file is a reported status, not a crash.
 */
export function extract(file, ext = extOf(file)) {
  const kind = EXTRACTORS[ext];
  if (!kind) return { ok: false, reason: `no extractor for ${ext || 'extensionless file'}`, text: '', extractor: null };
  try {
    if (kind === 'pdf') {
      const st = fs.statSync(file);
      if (st.size > MAX_BYTES) return { ok: false, reason: 'pdf too large to index', text: '', extractor: 'pdf' };
      const r = extractPdf(fs.readFileSync(file));
      return { ...r, extractor: 'pdf', text: clip(r.text) };
    }
    if (kind === 'ooxml') {
      const r = extractOoxml(file, ext);
      return { ...r, extractor: `ooxml-${ext.slice(1)}`, text: clip(r.text) };
    }
    const raw = readText(file);
    if (!raw.ok) return { ok: false, reason: raw.reason, text: '', extractor: kind };
    let r;
    if (kind === 'html') r = extractHtml(raw.text);
    else if (kind === 'csv') r = extractCsv(raw.text);
    else if (kind === 'json') r = extractJson(raw.text);
    else if (kind === 'ipynb') r = extractIpynb(raw.text);
    else r = { ok: true, text: raw.text };
    // Strip NULs and control chars that break FTS tokenisation.
    const clean = clip(r.text.replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/g, ' '));
    return { ...r, text: clean, extractor: kind };
  } catch (e) {
    return { ok: false, reason: String(e?.message || e), text: '', extractor: kind };
  }
}

function clip(s) {
  if (!s) return '';
  return s.length > MAX_CHARS ? s.slice(0, MAX_CHARS) : s;
}

export const SUPPORTED_FORMATS = Object.entries(EXTRACTORS).reduce((acc, [ext, kind]) => {
  (acc[kind] ||= []).push(ext);
  return acc;
}, {});
