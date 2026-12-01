// Chunking and embedding.
//
// Chunking is heading-aware, not fixed-window: markdown/HTML/RST headings start
// a new chunk, code is split on top-level declarations, prose falls back to
// paragraph boundaries with a character budget and one-chunk overlap so a query
// that straddles a boundary still matches.
//
// Embedding: a deterministic 384-dimensional feature-hashed encoder
// (word unigrams + bigrams + char 3-grams, signed hashing, L2-normalised) so
// cosine similarity is a dot product — the same contract a MiniLM ONNX model
// would give us. docs/SEARCH.md is explicit about this being the pluggable
// seam: drop in onnxruntime + all-MiniLM-L6-v2 and nothing else changes.
import { createHash } from 'node:crypto';

export const EMBED_DIM = 384;
const MAX_CHUNK_CHARS = 1100;
const MIN_CHUNK_CHARS = 60;
const OVERLAP_CHARS = 140;

const HEADING_RE = /^(#{1,6})\s+(.+?)\s*#*$/;
const SETEXT_RE = /^(.+)\n(=+|-{2,})\s*$/;
const MD_UNDERLINE_RE = /^([-=~^])\1{2,}\s*$/;

/** Split text into chunks carrying their nearest heading as context. */
export function chunkText(text, { name = '', ext = '' } = {}) {
  if (!text) return [];
  const lines = text.split(/\r?\n/);
  const isCode = ['.js', '.mjs', '.cjs', '.ts', '.tsx', '.jsx', '.rs', '.go', '.py', '.rb', '.java', '.kt', '.c', '.h', '.cpp', '.hpp', '.cs', '.php', '.swift', '.lua', '.sh', '.sql', '.css', '.scss'].includes(ext);

  const sections = [];
  let heading = name;
  let buf = [];
  let headingLevel = 0;

  const flush = () => {
    const body = buf.join('\n').trim();
    if (body) sections.push({ heading, level: headingLevel, body });
    buf = [];
  };

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const h = line.match(HEADING_RE);
    if (h) {
      flush();
      headingLevel = h[1].length;
      heading = h[2].trim();
      continue;
    }
    // setext heading: text followed by === or ---
    if (i + 1 < lines.length && line.trim() && /^(=+|-{2,})$/.test(lines[i + 1].trim()) && !MD_UNDERLINE_RE.test(line)) {
      flush();
      headingLevel = lines[i + 1].trim()[0] === '=' ? 1 : 2;
      heading = line.trim();
      i++;
      continue;
    }
    if (isCode) {
      // Keep top-level declarations with their following body.
      if (/^(export\s+)?(async\s+)?(function|class|const|let|var|def|fn|pub fn|struct|enum|impl|interface|type|func)\b/.test(line) && buf.length > 12) {
        flush();
      }
    }
    buf.push(line);
  }
  flush();

  const chunks = [];
  for (const sec of sections) {
    if (sec.body.length <= MAX_CHUNK_CHARS) {
      if (sec.body.length >= MIN_CHUNK_CHARS || chunks.length === 0) {
        chunks.push({ heading: sec.heading, text: sec.body });
      } else if (chunks.length) {
        chunks[chunks.length - 1].text += `\n${sec.body}`;
      }
      continue;
    }
    // Long section: split on paragraph boundaries, then hard-split if needed.
    const paras = sec.body.split(/\n{2,}/);
    let cur = '';
    const push = () => {
      if (cur.trim()) chunks.push({ heading: sec.heading, text: cur.trim() });
      cur = cur.slice(Math.max(0, cur.length - OVERLAP_CHARS));
    };
    for (const p of paras) {
      if (cur.length + p.length + 2 > MAX_CHUNK_CHARS && cur) push();
      if (p.length > MAX_CHUNK_CHARS) {
        for (let i = 0; i < p.length; i += MAX_CHUNK_CHARS - OVERLAP_CHARS) {
          chunks.push({ heading: sec.heading, text: p.slice(i, i + MAX_CHUNK_CHARS) });
        }
      } else {
        cur += (cur ? '\n\n' : '') + p;
      }
    }
    if (cur.trim().length >= 20) chunks.push({ heading: sec.heading, text: cur.trim() });
  }
  // Guarantee at least one chunk for tiny-but-real files.
  if (!chunks.length && text.trim()) chunks.push({ heading: name, text: text.trim().slice(0, MAX_CHUNK_CHARS) });
  return chunks.filter((c) => c.text.trim().length > 0).slice(0, 400);
}

// ------------------------------------------------------------- embeddings
const STOP = new Set(
  'a an and are as at be but by for if in into is it no not of on or such that the their then there these they this to was will with from we you your our i'.split(
    ' '
  )
);

function tokenize(s) {
  return s
    .toLowerCase()
    .replace(/[^a-z0-9_+#.\-\s/]/g, ' ')
    .split(/\s+/)
    .filter((t) => t.length > 1 && !STOP.has(t));
}

function hashFeature(feature, seed) {
  const h = createHash('sha1').update(`${seed}:${feature}`).digest();
  const idx = ((h[0] << 24) | (h[1] << 16) | (h[2] << 8) | h[3]) >>> 0;
  const sign = h[4] & 1 ? 1 : -1;
  return { idx: idx % EMBED_DIM, sign };
}

/**
 * Encode text into a unit vector. `weightByIdx` accumulates term frequencies,
 * then we apply sublinear TF scaling (1+log tf) like BM25/TF-IDF does, add
 * bigrams for word order, and char trigrams so typos and morphology still land
 * near each other.
 */
export function encode(text, { dim = EMBED_DIM } = {}) {
  const v = new Float32Array(dim);
  const toks = tokenize(text || '');
  if (!toks.length) return v;
  const counts = new Map();
  const bump = (f, w) => counts.set(f, (counts.get(f) || 0) + w);
  for (const t of toks) {
    bump(`w:${t}`, 1);
    for (let i = 0; i + 3 <= t.length; i++) bump(`c:${t.slice(i, i + 3)}`, 0.28);
    if (t.length > 5) {
      const stem = t.replace(/(ing|ed|es|s|ly)$/, '');
      if (stem.length > 3) bump(`w:${stem}`, 0.5);
    }
  }
  for (let i = 0; i + 1 < toks.length; i++) bump(`b:${toks[i]}_${toks[i + 1]}`, 0.6);

  for (const [f, c] of counts) {
    const { idx, sign } = hashFeature(f, 'sift-v1');
    v[idx] += sign * (1 + Math.log(1 + c));
  }
  let norm = 0;
  for (let i = 0; i < dim; i++) norm += v[i] * v[i];
  norm = Math.sqrt(norm);
  if (norm > 0) for (let i = 0; i < dim; i++) v[i] /= norm;
  return v;
}

export function toBlob(v) {
  return Buffer.from(v.buffer, v.byteOffset, v.byteLength);
}

export function fromBlob(buf) {
  // Copy out of the SQLite-owned buffer: it may be reused after the read.
  const copy = Buffer.from(buf);
  return new Float32Array(copy.buffer, copy.byteOffset, copy.byteLength / 4);
}

export function dot(a, b) {
  let s = 0;
  const n = Math.min(a.length, b.length);
  for (let i = 0; i < n; i++) s += a[i] * b[i];
  return s;
}

/** Average a set of vectors (used for "search more like this"). */
export function meanVector(vecs) {
  const out = new Float32Array(EMBED_DIM);
  if (!vecs.length) return out;
  for (const v of vecs) for (let i = 0; i < EMBED_DIM; i++) out[i] += v[i];
  let n = 0;
  for (let i = 0; i < EMBED_DIM; i++) n += out[i] * out[i];
  n = Math.sqrt(n) || 1;
  for (let i = 0; i < EMBED_DIM; i++) out[i] /= n;
  return out;
}
