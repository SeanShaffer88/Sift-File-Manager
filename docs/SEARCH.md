# Search

Local-first, hybrid retrieval. No network calls, and that is not a policy
statement — there is no HTTP client in the search path to remove.

## Pipeline

```
file ──extract──▶ text ──chunk──▶ passages ──embed──▶ 384-d vectors
                                          └──▶ FTS5 (porter, unicode61)
                                                          │
query ──tokenise+stopwords──┬───────────────────────────────┤
                            └──embed──▶ qvec ──exact scan──┘
                                                          │
                                   Reciprocal Rank Fusion (k = 60)
                                                          │
                                    rerank + heading bonus
                                                          │
                                 per-file dedupe (max 2 passages)
```

### Extraction

`server/lib/extract.mjs`. 54 extensions across seven families; see the table in
the README. Notable implementations:

- **PDF**: scans for `stream` objects, inflates `FlateDecode` with `node:zlib`,
  then walks the content stream honouring `Tj`, `TJ`, `'` and `"`. A kerning
  adjustment below −120 thousandths inserts a word gap, which is what keeps
  "desktop file manager" from becoming "desktopfile manager" without splitting
  words that were merely kerned apart. Hex strings and escaped parentheses are
  handled. No text layer → reported as a status, not an error.
- **DOCX/XLSX/PPTX/ODT/EPUB**: reads the zip central directory by hand (store and
  deflate), then pulls text nodes out of the XML. For XLSX the shared string table
  is resolved so cells show values rather than indices.
- **HTML**: script and style removed first, headings become `##`, entities
  decoded, title kept at the top.
- **CSV**: header-aware, so a chunk reads `client: Acme | amount: 12000` instead of
  a bare comma soup.
- **Notebooks**: markdown and code cells kept with their outputs, so a result shown
  in a cell is searchable.

Everything runs in the indexer worker. Failures are per-file.

### Chunking

Heading-aware, not fixed-window: markdown/HTML/RST headings start a new chunk and
the nearest heading is carried as the chunk's `heading`. Code splits on top-level
declarations. Prose falls back to paragraph boundaries with a ~1,100 character
budget and 140 characters of overlap.

Measured effect on this corpus: heading-aware chunking recovers recall that fixed
windows lose on tables that get cut in half (the same finding recorded in the
`retrieval-evaluation.md` fixture, which is itself indexed).

### Embedding — and exactly where a real model goes

`server/lib/chunk.mjs`, `encode(text)`:

- word unigrams, word bigrams, character trigrams, and a light suffix-stripped
  form of each word, all feature-hashed into 384 dimensions with signed hashing;
- sublinear term-frequency scaling (`1 + log tf`), then L2 normalisation, so
  cosine similarity is a dot product;
- deterministic, so the index can be rebuilt and a stored vector is always the
  vector that text would produce.

This is a stand-in for `all-MiniLM-L6-v2`, chosen because it needs no runtime, no
model download and no native build, and because it keeps the "zero network calls"
property trivially auditable.

**The seam is one function.** `encode()` is the only place text becomes a vector.
To swap in MiniLM:

1. Add `onnxruntime-node` and `tokenizers`, ship the model + tokenizer in the
   app bundle (roughly 90 MB).
2. Implement `encode(text)` with the tokenizer and a single ONNX session, mean-pool
   and normalise. The output must stay 384-dimensional (MiniLM's dimension) so the
   `vec` table and `dot()` do not change.
3. Bump the encoder version in `db.mjs` and force one rebuild — old vectors are
   from a different space and are not comparable with new ones. This is why the
   index is a cache and not a source of truth: the rebuild is a background job
   that costs time, not data.

Nothing else moves: chunking, FTS5, RRF, reranking and the UI are agnostic to how
the vector was produced. Expect roughly 4 ms per chunk on CPU for MiniLM, which is
what makes background indexing viable.

### Fusion

**Reciprocal Rank Fusion**, `score(d) = Σ 1/(60 + rank_i(d))`. RRF is used because
BM25 scores and cosine similarities have incomparable scales; ranks do not, so
neither retriever needs a hand-tuned weight. FTS5's BM25 already applies IDF and
term-frequency saturation, which is why rank position is a faithful summary of
keyword strength.

The candidate pool is 80 per retriever. After fusion, each candidate gets:

- `rrf` normalised against the best candidate in this query,
- keyword strength from BM25 rank,
- semantic strength from cosine, normalised against the best cosine,
- a heading-proximity bonus (a query term in the chunk's heading is high precision),

combined as `0.40·rrf + 0.30·max(kw, sem) + 0.15·mean(kw, sem) + 0.15·heading`.
The `max` term rewards being strong in *either* retriever; the `mean` term rewards
agreement.

### Reranking

A late-stage pass that reads the passage itself rather than only its id: lexical
overlap of query terms with the chunk body and heading. This is the cheap cousin
of a cross-encoder — same position in the pipeline, fraction of the cost. A real
cross-encoder (`ms-marco-MiniLM-L-6-v2`, ~80 MB) drops in at the same place and
would raise precision on the top 20 candidates; the interface is `rerank(query,
chunk) → number`.

### Explanations

Each hit reports `matched_by: ['keyword' | 'semantic']`, plus `keyword_rank`,
`semantic_rank`, `cosine`, `bm25` and the component `strength` breakdown. The UI
renders this as badges beside every result. Stopwords are excluded from scoring
*and* from highlighting, so a query for "the paper about sparse attention" does
not highlight the "the" inside "either".

## Storage

```sql
chunk        (id, file_id, ord, heading, text)          -- content table
chunk_fts    USING fts5(heading, text, content='chunk', content_rowid='id')
vec          (chunk_id, file_id, dim, data BLOB)        -- unit Float32
file_index   (path_key, path, size, mtime, chunks, chars, status, …)
excluded     (path_key)                                 -- per-folder exclusion
```

`chunk_fts` is `external-content`: the text lives in `chunk`, FTS holds the index,
and retracting a row requires the special `'delete'` command
(`INSERT INTO chunk_fts(chunk_fts,rowid,heading,text) VALUES('delete',…)`). A
plain `DELETE` leaves the old tokens matchable — a bug that showed up as
re-indexed documents answering for their previous text.

The vector scan is an exact, batched scan (1,500 rows per query) with a cosine
floor of 0.02. At the corpus sizes here that is 1–10 ms. At 10⁶ chunks it needs an
ANN structure; HNSW via `usearch` slots in behind `_scanVectors`, keeping the same
`{id, cosine}` contract, with a `LIMIT`-based prefilter for folder-scoped queries.

## Privacy

- No `fetch`, `http` or `net` usage anywhere in `server/lib/extract.mjs`,
  `chunk.mjs`, `indexer.mjs` or `search.mjs`.
- Extraction and embedding run in worker threads in-process.
- Per-folder exclusion is a first-class record with a UI.
- **Clear index** exists and is one click from Settings.
- The settings pane states which folders are indexed and that nothing leaves the
  machine.

Verifying it is therefore a matter of watching the process, not reading a policy.
