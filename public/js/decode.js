// Decoding the columnar listing payload.
//
// The server sends rows as parallel typed arrays (base64) plus one newline-joined
// name blob. For 100,000 entries that is ~2.2 MB instead of ~17 MB of JSON
// objects.
//
// Row *objects* are materialised lazily: `get(i)` builds one on demand and keeps
// a bounded cache. A virtualised list only ever needs ~40 of them, so opening a
// 100k folder allocates ~40 row objects instead of 100,000 — which is the
// difference between "listing a huge folder costs nothing" and "listing a huge
// folder doubles the heap".

export const KIND = ['file', 'dir', 'code', 'doc', 'rich', 'image', 'archive', 'other'];
const ROW_CACHE_MAX = 4096;

function fromB64(b64, Ctor) {
  if (!b64) return null;
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return new Ctor(bytes.buffer);
}

export class Listing {
  constructor(payload) {
    this.n = payload.n || 0;
    this.dir = payload.dir;
    this.rel = payload.rel;
    this.prefix = payload.prefix;
    this.parent = payload.parent;
    this.isRoot = payload.isRoot;
    this.breadcrumbs = payload.breadcrumbs || [];
    this.counts = payload.counts || { entries: 0, dirs: 0, files: 0, bytes: 0 };
    this.tookMs = payload.took_ms;
    this.wallMs = payload.wall_ms;
    this.statsIncluded = !!payload.stats_included;
    this.inherited = payload.inherited || null;
    this.ancestry = payload.ancestry || [];
    this.tagRows = payload.tags || [];
    this._colors = payload.row_colors || null;
    this._rowTags = payload.row_tags || null;

    this.names = payload.names ? payload.names.split('\n') : [];
    this._kind = fromB64(payload.columns.kind, Uint8Array) || new Uint8Array(this.n);
    this._size = fromB64(payload.columns.size, Float64Array);
    this._mtime = fromB64(payload.columns.mtime, Float64Array);
    this._link = fromB64(payload.columns.symlink, Uint8Array);
    this._cache = new Map();
    this._keys = [];
  }

  name(i) {
    return this.names[i] ?? '';
  }
  kind(i) {
    return this._kind[i];
  }
  isDir(i) {
    return this._kind[i] === 1;
  }
  // NaN is the "not known yet" sentinel: a lazily-filled listing has slots for
  // every row but only some of them answered. Reporting 0 would be a claim, and a
  // wrong one — the column must say "—" until the number is real.
  size(i) {
    if (!this._size) return null;
    const v = this._size[i];
    return Number.isFinite(v) ? v : null;
  }
  mtime(i) {
    if (!this._mtime) return null;
    const v = this._mtime[i];
    return Number.isFinite(v) ? v : null;
  }
  /**
   * Patch stats for rows that arrived from the lazy-metadata path.
   *
   * `stats` is the map returned by POST /api/stat/many, keyed by absolute path.
   * Rows are patched in place and any materialised row object is invalidated so
   * the next paint re-reads the numbers — no full listing reload, no re-sort.
   */
  fillStats(stats) {
    if (!stats) return 0;
    if (!this._size) this._size = new Float64Array(this.n).fill(NaN);
    if (!this._mtime) this._mtime = new Float64Array(this.n).fill(NaN);
    let patched = 0;
    for (let i = 0; i < this.n; i++) {
      const s = stats[this.prefix + this.names[i]] ?? stats[this.names[i]];
      if (!s) continue;
      this._size[i] = s.dir ? -1 : s.size;
      this._mtime[i] = s.mtime;
      this._cache.delete(i);
      patched++;
    }
    // statsIncluded stays false: it means "every row was stat-ed eagerly", and it
    // is the flag that tells the list to keep asking for the viewport. Flipping it
    // here would stop the fills after the first screenful.
    return patched;
  }

  /** Absolute paths of every row, in listing order (the lazy-stat request body). */
  paths() {
    return this.names.map((n) => this.prefix + n);
  }

  /** Materialise (or fetch) a row object. */
  get(i) {
    let row = this._cache.get(i);
    if (row) return row;
    row = {
      i,
      name: this.names[i] ?? '',
      kind: this._kind[i],
      dir: this._kind[i] === 1,
      size: this.size(i),
      mtime: this.mtime(i),
      link: this._link ? !!this._link[i] : false,
      color: (this._colors && this._colors[i]) || null,
      tags: (this._rowTags && this._rowTags[i]) || null,
      path: this.prefix + (this.names[i] ?? ''),
    };
    this._cache.set(i, row);
    this._keys.push(i);
    if (this._keys.length > ROW_CACHE_MAX) {
      const drop = this._keys.shift();
      this._cache.delete(drop);
    }
    return row;
  }

  /** Cache an updated row (e.g. after a stat backfill). */
  put(i, patch) {
    const row = this.get(i);
    Object.assign(row, patch);
    return row;
  }

  pathOf(i) {
    return this.prefix + this.name(i);
  }
}

export function decodeListing(payload) {
  return new Listing(payload);
}

// ------------------------------------------------------------------ sorting
// Sorting compares indices against the typed arrays directly: no row objects are
// allocated, so sorting 100,000 entries does not allocate 100,000 objects.
//
// A single cached Intl.Collator is used on purpose. `a.localeCompare(b, undefined,
// {numeric:true})` constructs collation machinery per *call*: measured at 493 ms
// for 100,000 names versus 26 ms through a cached Collator — a 19x difference
// that shows up directly as a frozen window when a big folder is opened.
const COLLATOR = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

const CMP = {
  name: (L, a, b) => COLLATOR.compare(L.names[a], L.names[b]),
  size: (L, a, b) => (L.size(b) ?? -1) - (L.size(a) ?? -1) || COLLATOR.compare(L.names[a], L.names[b]),
  mtime: (L, a, b) => (L.mtime(b) ?? 0) - (L.mtime(a) ?? 0) || COLLATOR.compare(L.names[a], L.names[b]),
  kind: (L, a, b) => L.kind(a) - L.kind(b) || COLLATOR.compare(L.names[a], L.names[b]),
  tags: (L, a, b) => {
    const ta = (L._rowTags && L._rowTags[a]?.length) || 0;
    const tb = (L._rowTags && L._rowTags[b]?.length) || 0;
    return tb - ta || COLLATOR.compare(L.names[a], L.names[b]);
  },
};

export function sortOrder(listing, key, dir = 1, dirsFirst = true) {
  const n = listing.n;
  const order = new Uint32Array(n);
  for (let i = 0; i < n; i++) order[i] = i;
  const cmp = CMP[key] || CMP.name;
  const arr = Array.from(order);
  arr.sort((a, b) => {
    if (dirsFirst) {
      const da = listing.kind(a) === 1 ? 0 : 1;
      const db = listing.kind(b) === 1 ? 0 : 1;
      if (da !== db) return da - db;
    }
    return dir * cmp(listing, a, b);
  });
  for (let i = 0; i < n; i++) order[i] = arr[i];
  return order;
}

export function filterOrder(listing, order, query) {
  if (!query) return order;
  const q = query.toLowerCase();
  const out = [];
  for (let k = 0; k < order.length; k++) {
    const i = order[k];
    if (listing.names[i].toLowerCase().includes(q)) out.push(i);
  }
  return Uint32Array.from(out);
}

export const SORTERS = CMP;
