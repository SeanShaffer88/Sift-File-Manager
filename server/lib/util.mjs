// Small shared helpers. No dependencies on purpose: the whole engine is
// Node 22 built-ins (node:sqlite, worker_threads, node:fs/promises).
import path from 'node:path';
import fs from 'node:fs';
import { performance } from 'node:perf_hooks';

export const SOURCE_EXT = new Set([
  '.js', '.mjs', '.cjs', '.ts', '.tsx', '.jsx', '.rs', '.go', '.py', '.rb',
  '.java', '.kt', '.c', '.h', '.cpp', '.hpp', '.cs', '.php', '.swift', '.lua',
  '.sh', '.zsh', '.sql', '.css', '.scss', '.toml', '.yaml', '.yml', '.ini',
]);
export const DOC_EXT = new Set(['.md', '.markdown', '.txt', '.rst', '.log', '.tex', '.org']);
export const RICH_EXT = new Set(['.pdf', '.docx', '.html', '.htm', '.csv', '.json', '.ndjson', '.ipynb']);
export const TEXTUAL_EXT = new Set([...SOURCE_EXT, ...DOC_EXT, ...RICH_EXT]);
export const IMAGE_EXT = new Set(['.png', '.jpg', '.jpeg', '.gif', '.webp', '.bmp', '.svg', '.avif']);
export const ARCHIVE_EXT = new Set(['.zip', '.tar', '.gz', '.7z', '.rar', '.xz']);

export function nowMs() {
  return performance.now();
}

export function clamp(n, lo, hi) {
  return Math.min(hi, Math.max(lo, n));
}

/** Normalise a user-supplied path into an absolute path under `root`. */
export function resolveInside(root, p) {
  if (p == null || p === '') return root;
  const abs = path.isAbsolute(p) ? path.normalize(p) : path.normalize(path.join(root, p));
  return abs;
}

/** True when `child` is `parent` or lives inside it (path-boundary safe). */
export function isInside(parent, child) {
  const rel = path.relative(parent, child);
  return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel));
}

export function extOf(name) {
  const i = name.lastIndexOf('.');
  if (i <= 0) return '';
  return name.slice(i).toLowerCase();
}

export function humanBytes(n) {
  if (n == null) return '—';
  if (n < 1024) return `${n} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let v = n / 1024;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u++;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[u]}`;
}

export function escapeHtml(s) {
  return String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
}

export function highlightToHtml(escapedText, mark) {
  // `mark` is a substring like \u0001matched\u0002 produced by our own code.
  return escapedText.split('\u0001').join(`<${mark}>`).split('\u0002').join(`</${mark}>`);
}

export async function exists(p) {
  try {
    await fs.promises.access(p);
    return true;
  } catch {
    return false;
  }
}

export function sha1like(s) {
  // FNV-1a 32-bit, twice, for cheap stable ids. Not cryptographic.
  let h1 = 0x811c9dc5;
  let h2 = 0x01000193;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    h1 = (h1 ^ c) * 0x01000193 >>> 0;
    h2 = (h2 + c * (i + 7)) >>> 0;
    h2 = (h2 ^ (h2 >>> 13)) >>> 0;
  }
  return h1.toString(36) + h2.toString(36);
}

export function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

/** A tiny ring buffer used for percentile stats (frame times, op latencies). */
export class Ring {
  constructor(size = 512) {
    this.size = size;
    this.buf = new Float64Array(size);
    this.i = 0;
    this.n = 0;
  }
  push(v) {
    this.buf[this.i] = v;
    this.i = (this.i + 1) % this.size;
    if (this.n < this.size) this.n++;
  }
  values() {
    return Array.from(this.buf.subarray(0, this.n)).sort((a, b) => a - b);
  }
  p(q) {
    const v = this.values();
    if (!v.length) return 0;
    const idx = clamp(Math.ceil((q / 100) * v.length) - 1, 0, v.length - 1);
    return v[idx];
  }
  get mean() {
    const v = this.values();
    if (!v.length) return 0;
    return v.reduce((a, b) => a + b, 0) / v.length;
  }
  get max() {
    const v = this.values();
    return v.length ? v[v.length - 1] : 0;
  }
}
