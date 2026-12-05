// Hybrid retrieval: BM25 (FTS5) + dense vectors, fused with Reciprocal Rank
// Fusion, then optionally re-ranked by looking at the passage itself.
//
// Why RRF: the two retrievers have incomparable score scales. RRF only uses
// ranks, so a strong keyword hit and a strong semantic hit both contribute
// without one hand-tuned weight drowning the other:
//     score(d) = sum over retrievers of 1 / (k + rank_i(d)),  k = 60
//
// The vector scan is a batched exact scan over SQLite (no ANN dependency). At
// the corpus sizes this build targets that is a few milliseconds; docs/SEARCH.md
// documents the FAISS/usearch swap-in point for 10^6-chunk corpora.
import { chunkText, encode, dot } from './chunk.mjs';
import { activeEncoder, encoderFloor } from './embed.mjs';
import { knnReady, knn } from './vecstore.mjs';
import { matchNamesAndPaths } from './nameindex.mjs';
import { normKey } from './db.mjs';
import path from 'node:path';

// The folder separator as a LIKE pattern spells it (ESCAPE '\'). Keys are
// normalised paths, so on Windows the separator is a backslash, which must
// be escaped; a pattern spelt with '/' matched nothing below a folder there.
const SEP_LIKE = path.sep.replace(/[%_\\]/g, '\\$&');

const RRF_K = 60;
// The cosine treated as a confident semantic match comes from the encoder, not
// from here: it is a property of the encoder, not of the corpus (see
// docs/SEARCH.md). The hashed encoder's 0.25 was measured over every chunk in
// the demo corpus — real paraphrases 0.200-0.509 at the top, no-answer queries
// 0.083-0.115, median chunk near 0.02.

const CANDIDATES = 80;
const SCAN_BATCH = 1500;

const HIGHLIGHT_OPEN = '\u0001';
const HIGHLIGHT_CLOSE = '\u0002';

/** Build a safe FTS5 MATCH expression from free text. */
export function ftsQuery(q) {
  // Same stopword rules as the ranker: if a term is worthless for scoring it is
  // worthless for matching, and matching on it would flood the candidate pool.
  const terms = queryTerms(q);
  if (!terms.length) return null;
  return terms.map((t) => `"${t.replace(/"/g, '')}"*`).join(' OR ');
}

// Stopwords must not be scored or highlighted: "the" appears in "either", and a
// term that matches everywhere carries no signal. This mirrors what BM25's IDF
// term already does inside FTS5, and keeps the explanation honest.
const STOP = new Set(
  'a about above after again all am an and any are as at be because been being below between both but by can did do does doing down during each few for from further had has have having he her here hers him his how i if in into is it its itself just me more most my no nor not now of off on once only or other our out over own same she should so some such than that the their them then there these they this those through to too under until up very was we were what when where which while who whom why will with would you your'.split(
    ' '
  )
);

export function queryTerms(q) {
  return [
    ...new Set(
      String(q || '')
        .toLowerCase()
        .replace(/[^\p{L}\p{N}+#._-]+/gu, ' ')
        .split(/\s+/)
        .map((t) => t.replace(/^[._-]+|[._-]+$/g, ''))
        .filter((t) => t.length > 1 && !STOP.has(t))
    ),
  ].slice(0, 12);
}

function boundaryRe(term) {
  const esc = term.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  // Word boundary when the term starts/ends with a word character.
  const left = /^\w/.test(term) ? '\\b' : '';
  const right = /\w$/.test(term) ? '\\b' : '';
  return new RegExp(`${left}(${esc})${right}`, 'gi');
}

function snippetFor(text, terms, { width = 260 } = {}) {
  const clean = text.replace(/\s+/g, ' ');
  const lower = clean.toLowerCase();
  const positions = [];
  for (const t of terms) {
    for (const m of lower.matchAll(boundaryRe(t.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/\\/g, '')))) {
      positions.push(m.index);
      if (positions.length > 600) break;
    }
  }
  let start = 0;
  let bestHits = 0;
  // Slide a window over the match positions to find the densest passage.
  if (positions.length) {
    positions.sort((a, b) => a - b);
    for (let i = 0; i < positions.length; i++) {
      let hits = 0;
      for (let j = i; j < positions.length && positions[j] - positions[i] < width; j++) hits++;
      if (hits > bestHits) {
        bestHits = hits;
        start = Math.max(0, positions[i] - 60);
      }
    }
  }
  const end = Math.min(clean.length, start + width);
  let body = clean.slice(start, end).trim();
  for (const t of [...terms].sort((a, b) => b.length - a.length)) {
    body = body.replace(boundaryRe(t), `${HIGHLIGHT_OPEN}$1${HIGHLIGHT_CLOSE}`);
  }
  return {
    text: body,
    prefix: start > 0 ? '…' : '',
    suffix: end < clean.length ? '…' : '',
    hits: bestHits,
    matched_any: bestHits > 0,
  };
}

/** Heading proximity is a cheap, high-precision signal; keep it bounded. */
function headingBonus(terms, heading) {
  if (!heading) return 0;
  const h = heading.toLowerCase();
  let n = 0;
  for (const t of terms) if (h.includes(t)) n++;
  return terms.length ? Math.min(1, (n / terms.length) * 1.5) : 0;
}

export class SearchEngine {
  constructor({ db }) {
    this.db = db;
    this.stmt = {};
    this.floor = encoderFloor();
    this._encoder = null;
  }

  /** The encoder the stored vectors were made by; loaded once, on first use. */
  async encoder() {
    if (!this._encoder) this._encoder = await activeEncoder();
    return this._encoder;
  }

  _s(pathKey) {
    return (this.stmt[pathKey] ||= this.db.prepare(pathKey));
  }

  /**
   * @param {string} query
   * @param {object} o
   * @param {string|null} o.rootFolder  restrict to a folder subtree ("Filter current folder")
   * @param {boolean} o.directOnly      with rootFolder: only files directly in
   *                                      that folder, not below it (scope "folder";
   *                                      see resolveScope in nav.mjs)
   * @param {boolean} o.semantic        enable the dense retriever (default true)
   * @param {boolean} o.keyword         enable BM25 (default true)
   * @param {number}  o.limit
   */
  async search(query, o = {}) {
    const t0 = performance.now();
    const limit = o.limit ?? 40;
    const useSemantic = o.semantic !== false;
    const useKeyword = o.keyword !== false;
    const folder = o.rootFolder ? normKey(o.rootFolder) : null;
    const q = String(query || '').trim();
    const terms = queryTerms(q);
    if (!q) return { query: q, hits: [], took_ms: 0, retriever: { keyword: 0, semantic: 0 }, mode: 'empty' };

    const ranks = new Map(); // chunk_id -> {bm25, vec, ...}
    const bump = (id, retriever, rank, extra = {}) => {
      let rec = ranks.get(id);
      if (!rec) {
        rec = { id, rrf: 0, bm25_rank: null, vec_rank: null, name_rank: null, bm25: null, cos: null, ...extra };
        ranks.set(id, rec);
      }
      rec.rrf += 1 / (RRF_K + rank);
      if (retriever === 'bm25') {
        rec.bm25_rank = rank;
        if (extra.bm25 != null) rec.bm25 = extra.bm25;
      } else if (retriever === 'name') {
        rec.name_rank = rank;
      } else {
        rec.vec_rank = rank;
        if (extra.cos != null) rec.cos = extra.cos;
      }
    };

    let keywordCount = 0;
    if (useKeyword) {
      const match = ftsQuery(q);
      if (match) {
        const esc = folder ? folder.replace(/[%_\\]/g, '\\$&') : null;
        // directOnly: the file's key sits under the folder with no further
        // separator — it is in the folder, not in one of its subfolders.
        const direct = folder && o.directOnly ? ` AND i.path_key LIKE ? ESCAPE '\\' AND i.path_key NOT LIKE ? ESCAPE '\\'` : '';
        const sql = folder
          ? `SELECT f.rowid AS id, bm25(chunk_fts) AS s
               FROM chunk_fts f JOIN chunk c ON c.id=f.rowid JOIN file_index i ON i.id=c.file_id
              WHERE chunk_fts MATCH ? AND (i.path_key = ? OR i.path_key LIKE ? ESCAPE '\\')${direct}
              ORDER BY s LIMIT ?`
          : `SELECT rowid AS id, bm25(chunk_fts) AS s FROM chunk_fts WHERE chunk_fts MATCH ? ORDER BY s LIMIT ?`;
        const args = folder
          ? [match, folder, esc + SEP_LIKE + '%', ...(o.directOnly ? [esc + SEP_LIKE + '%', esc + SEP_LIKE + '%' + SEP_LIKE + '%'] : []), CANDIDATES]
          : [match, CANDIDATES];
        try {
          const rows = this.db.prepare(sql).all(...args);
          rows.forEach((r, i) => bump(r.id, 'bm25', i + 1, { bm25: r.s }));
          keywordCount = rows.length;
        } catch {
          /* malformed FTS expression: treat as no keyword hits */
        }
      }
    }

    // The third list: files whose name or path holds the words (the trigram
    // index over names and paths), each standing for its first passage. A
    // file called invoice-2026-11.md is about invoices whatever its text says.
    let nameCount = 0;
    if (useKeyword) {
      try {
        const inScope = (k) => {
          if (!folder) return true;
          if (k === folder) return true;
          if (!k.startsWith(folder + path.sep)) return false;
          return !o.directOnly || !k.slice(folder.length + 1).includes(path.sep);
        };
        const named = matchNamesAndPaths(this.db, [q, ...terms], { limit: 200 }).filter((h) => !h.is_dir && inScope(h.path_key));
        if (named.length) {
          const keys = named.map((h) => h.path_key);
          const firstChunk = new Map(
            this.db
              .prepare(`SELECT i.path_key AS k, MIN(c.id) AS id FROM file_index i JOIN chunk c ON c.file_id = i.id WHERE i.path_key IN (${keys.map(() => '?').join(',')}) GROUP BY i.id`)
              .all(...keys)
              .map((r) => [r.k, Number(r.id)])
          );
          for (const h of named) {
            const id = firstChunk.get(h.path_key);
            if (id == null || nameCount >= CANDIDATES) continue;
            bump(id, 'name', ++nameCount);
          }
        }
      } catch {
        /* no name index in this database: two lists, as before */
      }
    }

    let semanticCount = 0;
    let vectorTop = [];
    if (useSemantic) {
      // A query is encoded as a query: bge is trained with an instruction in
      // front of a search and none in front of a passage.
      const enc = await this.encoder();
      const qv = await (enc.encodeQuery ? enc.encodeQuery(q) : enc.encode(q));
      vectorTop = this._nearest(qv, folder, CANDIDATES, !!o.directOnly);
      vectorTop.forEach((r, i) => bump(r.id, 'vec', i + 1, { cos: r.cos }));
      semanticCount = vectorTop.length;
    }

    // Fetch the chunk + file rows for the fused shortlist.
    const ids = [...ranks.values()]
      .sort((a, b) => b.rrf - a.rrf)
      .slice(0, Math.max(limit * 2, 40))
      .map((r) => r.id);
    if (!ids.length) {
      return {
        query: q,
        hits: [],
        took_ms: round(performance.now() - t0),
        retriever: { keyword: keywordCount, semantic: semanticCount, name: nameCount },
        vector_index: this.vectorIndex || 'scan',
        mode: folder ? 'filtered' : 'all',
      };
    }
    const placeholders = ids.map(() => '?').join(',');
    const rows = this.db
      .prepare(
        `SELECT c.id, c.file_id, c.ord, c.heading, c.text,
                i.path, i.name, i.ext, i.size, i.mtime
           FROM chunk c JOIN file_index i ON i.id = c.file_id
          WHERE c.id IN (${placeholders})`
      )
      .all(...ids);
    const byId = new Map(rows.map((r) => [r.id, r]));

    // Normalise each retriever's strength into 0..1 before blending. FTS5 already
    // applied real BM25 (IDF + tf saturation) to produce bm25_rank, so rank
    // position is a faithful proxy for keyword strength; cosine is rescaled
    // against the best candidate in this query.
    const cand = [...ranks.values()].filter((r) => byId.has(r.id));
    const bestCos = Math.max(1e-6, ...cand.map((r) => r.cos ?? 0));
    const bestRrf = Math.max(1e-6, ...cand.map((r) => r.rrf));
    const kwCount = cand.filter((r) => r.bm25_rank != null).length || 1;
    const nameCountCand = cand.filter((r) => r.name_rank != null).length || 1;

    const hits = [];
    for (const rec of cand) {
      const row = byId.get(rec.id);
      // Lexical strength: the words in the text, or in the name and path.
      const kwText = rec.bm25_rank == null ? 0 : 1 - (rec.bm25_rank - 1) / kwCount;
      const kwName = rec.name_rank == null ? 0 : 1 - (rec.name_rank - 1) / nameCountCand;
      const kw = Math.max(kwText, kwName);
      const rawSem = rec.cos == null ? 0 : Math.max(0, rec.cos);
      // Rescale against the best cosine *in this query*, but never past a floor of
      // the query's raw best. Without that floor, a query with no real semantic
      // match (best cosine 0.09) would still present its top row as "strength 1.0,
      // score 0.78" — a wrong answer wearing a confident number. The floor is what
      // makes "I have nothing for you" score like nothing.
      const sem = rawSem / Math.max(bestCos, this.floor);
      const rrf = rec.rrf / bestRrf;
      const head = headingBonus(terms, row.heading);
      // Consensus first (both retrievers agree), then single-retriever strength,
      // then heading proximity as a tie-breaker. An absolute cosine term keeps a
      // weak-everything query from being normalised into looking strong.
      const raw = 0.4 * rrf + 0.3 * Math.max(kw, sem) + 0.15 * (kw + sem) / 2 + 0.15 * head;
      const score = raw * (0.6 + 0.4 * Math.min(1, rawSem / this.floor));
      const snip = snippetFor(row.text, terms);
      hits.push({
        chunk_id: row.id,
        file_id: row.file_id,
        path: row.path,
        name: row.name,
        ext: row.ext,
        size: row.size,
        mtime: row.mtime,
        heading: row.heading,
        snippet: snip.text,
        snippet_prefix: snip.prefix,
        snippet_suffix: snip.suffix,
        matched_any: snip.matched_any,
        score: round(score, 3),
        rrf: round(rec.rrf),
        keyword_rank: rec.bm25_rank,
        semantic_rank: rec.vec_rank,
        name_rank: rec.name_rank,
        cosine: rec.cos == null ? null : round(rec.cos, 3),
        bm25: rec.bm25 == null ? null : round(rec.bm25, 3),
        strength: { keyword: round(kw, 3), semantic: round(sem, 3), rrf: round(rrf, 3), heading: round(head, 3) },
        // Honest labelling for the UI: a purely semantic hit whose raw cosine is
        // below the confident floor is a weak match, and saying so is better than
        // presenting it with the same weight as a real one.
        semantic_confidence: rec.cos == null ? null : rawSem >= this.floor ? 'confident' : 'weak',
        // Explainability: the UI shows WHY a row surfaced.
        matched_by: [rec.bm25_rank != null ? 'keyword' : null, rec.name_rank != null ? 'name' : null, rec.vec_rank != null ? 'semantic' : null].filter(Boolean),
      });
    }
    hits.sort((a, b) => b.score - a.score);
    const deduped = [];
    const seenFile = new Map();
    for (const h of hits) {
      const n = seenFile.get(h.path) || 0;
      if (n >= 2) continue; // at most 2 passages per file keeps the list scannable
      seenFile.set(h.path, n + 1);
      deduped.push(h);
      if (deduped.length >= limit) break;
    }
    return {
      query: q,
      terms,
      hits: deduped,
      took_ms: round(performance.now() - t0),
      retriever: { keyword: keywordCount, semantic: semanticCount, name: nameCount },
      // Which way the nearest passages were found: sqlite-vec, or the scan.
      vector_index: this.vectorIndex || 'scan',
      encoder: (await this.encoder()).id,
      mode: folder ? 'filtered' : 'all',
      fusion: 'rrf',
      reranked: true,
    };
  }

  /**
   * The nearest chunks: from sqlite-vec when it is loaded and its table is in
   * step with `vec`, else from the scan. Within a folder, sqlite-vec is asked
   * for more than needed and what lies outside is dropped; when too little is
   * left the scan answers instead, so a folder never gets fewer answers than
   * the scan would give it.
   */
  _nearest(qv, folder, topN, directOnly = false) {
    if (knnReady(this.db)) {
      try {
        if (!folder) {
          this.vectorIndex = 'sqlite-vec';
          return knn(this.db, qv, topN);
        }
        const wide = knn(this.db, qv, topN * 10);
        if (wide.length) {
          const marks = wide.map(() => '?').join(',');
          const keyOf = new Map(
            this.db
              .prepare(`SELECT c.id AS id, i.path_key AS k FROM chunk c JOIN file_index i ON i.id = c.file_id WHERE c.id IN (${marks})`)
              .all(...wide.map((r) => r.id))
              .map((r) => [Number(r.id), r.k])
          );
          const inside = wide.filter((r) => {
            const k = keyOf.get(r.id);
            if (!k) return false;
            if (k === folder) return true;
            if (!k.startsWith(folder + path.sep)) return false;
            return !directOnly || !k.slice(folder.length + 1).includes(path.sep);
          });
          if (inside.length >= Math.min(topN, 10)) {
            this.vectorIndex = 'sqlite-vec';
            return inside.slice(0, topN);
          }
        }
      } catch {
        /* the scan answers */
      }
    }
    this.vectorIndex = 'scan';
    return this._scanVectors(qv, folder, topN, directOnly);
  }

  _scanVectors(qv, folder, topN, directOnly = false) {
    const esc = folder ? folder.replace(/[%_\\]/g, '\\$&') : null;
    const direct =
      folder && directOnly ? ` AND i.path_key LIKE ? ESCAPE '\\' AND i.path_key NOT LIKE ? ESCAPE '\\'` : '';
    const stmt = folder
      ? this.db.prepare(
          `SELECT v.chunk_id AS id, v.data AS data
             FROM vec v JOIN file_index i ON i.id = v.file_id
            WHERE (i.path_key = ? OR i.path_key LIKE ? ESCAPE '\\')${direct}
            LIMIT ? OFFSET ?`
        )
      : this.db.prepare('SELECT chunk_id AS id, data AS data FROM vec LIMIT ? OFFSET ?');
    const top = [];
    let offset = 0;
    for (;;) {
      let rows;
      try {
        rows = folder
          ? stmt.all(folder, esc + SEP_LIKE + '%', ...(directOnly ? [esc + SEP_LIKE + '%', esc + SEP_LIKE + '%' + SEP_LIKE + '%'] : []), SCAN_BATCH, offset)
          : stmt.all(SCAN_BATCH, offset);
      } catch {
        break;
      }
      if (!rows.length) break;
      for (const r of rows) {
        const copy = Buffer.from(r.data);
        const v = new Float32Array(copy.buffer, copy.byteOffset, copy.byteLength / 4);
        const cos = dot(qv, v);
        if (cos <= 0.02) continue;
        if (top.length < topN) {
          top.push({ id: r.id, cos });
          if (top.length === topN) top.sort((a, b) => b.cos - a.cos);
        } else if (cos > top[top.length - 1].cos) {
          top[top.length - 1] = { id: r.id, cos };
          top.sort((a, b) => b.cos - a.cos);
        }
      }
      if (rows.length < SCAN_BATCH) break;
      offset += SCAN_BATCH;
    }
    return top.sort((a, b) => b.cos - a.cos);
  }

  /** "More like this": mean of a chunk's neighbours, then vector search. */
  similar(chunkId, limit = 12) {
    const row = this.db.prepare('SELECT v.data FROM vec v WHERE v.chunk_id=?').get(chunkId);
    if (!row) return { hits: [] };
    const copy = Buffer.from(row.data);
    const qv = new Float32Array(copy.buffer, copy.byteOffset, copy.byteLength / 4);
    const top = this._scanVectors(qv, null, limit + 1).filter((r) => r.id !== chunkId);
    const rows = top.length
      ? this.db
          .prepare(
            `SELECT c.id, c.heading, c.text, i.path, i.name FROM chunk c JOIN file_index i ON i.id=c.file_id
              WHERE c.id IN (${top.map(() => '?').join(',')})`
          )
          .all(...top.map((t) => t.id))
      : [];
    const byId = new Map(rows.map((r) => [r.id, r]));
    return {
      hits: top
        .map((t) => {
          const r = byId.get(t.id);
          return r ? { ...r, cosine: round(t.cos, 3) } : null;
        })
        .filter(Boolean),
    };
  }
}

function round(n, d = 2) {
  const f = 10 ** d;
  return Math.round(n * f) / f;
}

export { HIGHLIGHT_OPEN, HIGHLIGHT_CLOSE };
