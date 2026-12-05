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

`server/lib/extract.mjs`. 53 extensions — 25 code, 11 plain-text, 5 OOXML
containers, 3 JSON, 3 HTML, 2 CSV, 2 markdown, and one each for PDF and
notebooks. `SUPPORTED_FORMATS` is the source of truth; the README's table
regroups the same list by purpose. Notable implementations:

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

**The seam is now concrete.** `server/lib/embed.mjs` is a registry of named
encoders; each profile carries its own dimension and its own cosine floor, and
one encoder is active per process, chosen from the environment:

    SIFT_EMBED=minilm  SIFT_EMBED_MODEL=/dir/holding/model.onnx+vocab.txt

Unset, the hashed encoder above is active — the default install stays
zero-dependency, and `onnxruntime-node` is only imported when a model is asked
for. `server/lib/minilm.mjs` implements the MiniLM path: a hand-written WordPiece
tokeniser (so `tokenizers` is not needed either), one ONNX session, mean-pooling
over the attention mask, L2 normalisation. The output stays 384-dimensional, so
the `vec` table and `dot()` do not change; chunking, FTS5, RRF, reranking and the
UI are agnostic to how the vector was produced.

**An index belongs to one encoder.** `db.mjs` records the active encoder id in
its meta table; an index opened under a different id is emptied and rebuilt from
source, because vectors from two spaces are not comparable and mixing them would
be quiet corruption. The index is a cache, so the rebuild costs time, not data.

**Stated plainly: the MiniLM path has not yet run against real weights.** The
checkout that wrote it has no network to fetch a model with; its tokeniser and
pooling are tested against a stub session (`test/embed.test.mjs`), and the real
path needs `npm i onnxruntime-node`, a `model.onnx` and its `vocab.txt`. Until
that run has happened, treat the encoder as landed but not verified — the same
honesty the native shell applies to features no screen has seen.

### bge-small: a sentence model on the CPU, offline

`server/lib/bge.mjs` is the third encoder: **BAAI/bge-small-en-v1.5**, the
quantized ONNX export (34 MB, 384 dimensions, so the `vec` table does not
change), run by `onnxruntime-node` on a few CPU threads in the index and search
workers, never on the server's own thread.

To turn it on, once:

    npm run fetch-model            # the model, into models/ beside Sift (or SIFT_MODELS)
    npm install onnxruntime-node   # runs it
    npm install sqlite-vec         # optional: nearest neighbours in SQLite

`npm run fetch-model` is the only part of Sift that touches the network, and
only when a person runs it. It downloads two files from Hugging Face at a pinned
commit, checks the model against its published SHA-256 and the vocabulary
against its git blob id, and keeps neither unless it matches. Sift itself never
downloads anything. With the model and the runtime there, `SIFT_EMBED=auto` (the
default) uses bge-small, and the index is rebuilt under it in the background;
with either missing, it keeps the hashed encoder. `SIFT_EMBED=bge` asks for it
and says why when it cannot be had; `SIFT_EMBED=hashed` keeps the built-in one.

What it does that the model was trained for, because a near miss is a quiet loss
of quality:

- **BERT's own basic tokeniser**: lowercase, accents stripped, punctuation and
  CJK characters split into their own tokens, then WordPiece, up to 512 tokens.
  The MiniLM adapter's tokeniser keeps `report.md` and `a-b` as one word, which
  no BERT model has seen; bge does not use it.
- **CLS pooling**: the sentence is the `[CLS]` token's state, L2-normalised.
  bge is not mean-pooled.
- **Queries are asked as queries**: a search is prefixed with
  `Represent this sentence for searching relevant passages: `, as bge-v1.5 was
  trained for retrieval; a passage is not.
- **Encoding outside the write lock**: every vector of a file is made before the
  database is asked to write. Made inside the transaction, a long file held the
  write lock for seconds, and a tag or an operation's record waited behind it.

Its floor (0.6) is provisional: bge-v1.5 puts unrelated text higher than MiniLM
does. `npm run measure:floor` on a real corpus is how it should be set.

### sqlite-vec, when it is installed

`server/lib/vecstore.mjs`. With `sqlite-vec` installed, every connection loads
it (extensions are allowed for that one load and then turned off again) and a
`vec0` table, `vec_knn`, answers nearest neighbours by cosine inside SQLite.
It is a cache of `vec`, which stays the record: the index worker brings it into
step a moment after it writes, and search asks it only while the two hold the
same number of rows; otherwise the scan answers. A stale KNN table can make
search slower, never wrong. Within a folder, sqlite-vec is asked for ten times
what is needed and what lies outside is dropped; when too little is left, the
scan answers. Each search says which answered (`vector_index`).

### Names and paths, as a third list

The name index has an FTS5 table with the `trigram` tokeniser over every name
and path (`name_fts`), kept in step by triggers on `name_entry`, so any three
letters of a name or a folder find it, in any case. Content search fuses it as a
third ranked list beside BM25 and the vectors, in the same RRF: a file whose
name or folder holds the words stands for its first passage, a match in the
name counting five times one in the path. `matched_by` says `name`, and the
badge says so. The palette's name search uses the same index for three letters
or more, and `LIKE` below that.

**Stated plainly: bge-small has not run against its real weights in this
checkout.** Its tokeniser, pooling, query instruction and the session's inputs
are tested against a stand-in runtime (`test/bge.test.mjs`); a run with the
fetched model and `onnxruntime-node`, and the floor measured from it, are what
is left.

### Fusion

**Reciprocal Rank Fusion**, `score(d) = Σ 1/(60 + rank_i(d))`. RRF is used because
BM25 scores and cosine similarities have incomparable scales; ranks do not, so
neither retriever needs a hand-tuned weight. FTS5's BM25 already applies IDF and
term-frequency saturation, which is why rank position is a faithful summary of
keyword strength.

The candidate pool is 80 per retriever. After fusion, each candidate gets:

- `rrf` normalised against the best candidate in this query,
- keyword strength from BM25 rank,
- semantic strength from cosine, normalised against `max(best cosine, 0.25)`,
- a heading-proximity bonus (a query term in the chunk's heading is high precision),

combined as `0.40·rrf + 0.30·max(kw, sem) + 0.15·mean(kw, sem) + 0.15·heading`,
then multiplied by a confidence factor `0.6 + 0.4·min(1, cosine/0.25)`. The `max`
term rewards being strong in *either* retriever; the `mean` term rewards agreement.

### Why there is a floor on the normalisation

Normalising a score against the best candidate *in the same query* is the standard
move, and on its own it guarantees a confident-looking answer to every question:
if nothing in the corpus is relevant, the least-bad row still becomes "strength
1.0" by definition. This shipped, and a query for `inexpensive explorer` returned
an unrelated source file with **score 0.78** — correct arithmetic, dishonest
output. The user sees a number with no way to know the distribution behind it.

The floor is empirical. Over every chunk in the demo corpus:

| Query | Kind | Top cosine | 2nd | p5 | Median |
|---|---|---|---|---|---|
| `sparse attention` | paraphrase | 0.509 | 0.311 | 0.225 | 0.055 |
| `the paper about sparse attention` | paraphrase | 0.401 | 0.283 | 0.166 | 0.036 |
| `why is undo dangerous…` | paraphrase | 0.238 | 0.138 | 0.124 | 0.008 |
| `quantum chromodynamics lattice` | no answer exists | 0.115 | 0.113 | 0.079 | 0.018 |
| `inexpensive explorer` | no answer exists | 0.091 | 0.076 | 0.061 | −0.011 |
| `zzz qqq xxxx` | no answer exists | 0.083 | 0.079 | 0.059 | 0.000 |

Paraphrases sit at 0.200–0.51; queries with no answer at all top out at 0.115.
**0.25** splits that gap. Two consequences:

1. A noise query now scores 0.40 instead of 0.78, and only ever as a "weak match".
2. The UI labels those hits `fuzzy · weak match` in a dashed, unfilled badge,
   so they are visibly different from a keyword hit or a confident fuzzy one.
   The number is no longer the only signal.

`test/search.test.mjs` asserts both directions: a corpus with no answer to a
query must not produce a hit scoring ≥ 0.7, and the same corpus must still answer
a question it *can* answer. The threshold is a property of the **encoder**, so it
lives with the encoder: each profile in `server/lib/embed.mjs` carries its own
floor, and search reads the active one. The hashed encoder's 0.25 is the table
above. MiniLM's profile declares 0.35, from the documented distributions
(unrelated text near 0.0–0.1, real matches near 0.6–0.9) — provisional until
measured, because a floor carried over from another encoder would be wrong by
substitution. `npm run measure:floor` prints the table for whatever encoder is
active and whatever index is built; run it after first indexing with a new
encoder and set the profile's floor between where the paraphrase queries bottom
out and where the no-answer queries top out.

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

**The badge says `fuzzy` where the API says `semantic`.** The API's name for
the second retriever dates from when a sentence model was the plan, and it is
in field names that tests and the page rely on. What a person reads is another
matter: the encoder in this build matches pieces of words, so a badge that
said `semantic` promised synonyms it cannot find. Since 1.7.0 the badges read
`keyword`, `fuzzy`, `keyword + fuzzy` and `fuzzy · weak match`, the toggle
reads *Fuzzy*, and each says what it means when pointed at. The words are in
one file, `public/js/labels.js`. When `encode()` is a real sentence model,
that file is where the word changes back, and the floor above is measured
again.

### Case, accents and Unicode

What matches what, tried and kept as tests in `test/text-matching.test.mjs`.
A letter with an accent can be written two ways: as one character, or as the
letter followed by a combining mark. macOS hands back file names the second
way, and most typing produces the first. The two look the same and are
different strings.

| | Case | Accents | The two ways of writing an accent | Other scripts |
|---|---|---|---|---|
| **Keyword search** (FTS5, `porter unicode61 remove_diacritics 2`) | ignored | ignored: `resume` finds `résumé` | both found, by either | indexed. Not joined: Korean or Japanese text written the decomposed way is found only by a query written the same way |
| **Fuzzy retriever** (`encode()` in `chunk.mjs`) | ignored | **a gap in the word**: `résumé` is read as `r` and `sum` | the same gap either way | **not read at all**: it keeps `a`–`z`, digits and a few signs |
| **Name search** (the name index) | ignored | kept: `resume` does not find `résumé.pdf` | not joined | matched as written |
| **Tags** | kept: `Urgent` and `urgent` are two tags | kept | not joined: two tags that look the same | as written |
| **Paths**, for tags and folder colours | kept, except on Windows, where a path is lower-cased first | kept | not joined | as written |

Word endings are folded by the keyword search and by nothing else: `run`
finds `Running`.

What follows from the table:

- **Search in a language other than English leans on the keyword retriever
  alone.** The fuzzy one has nothing to say about text outside unaccented
  Latin letters. It is one regular expression in `tokenize()`, and widening
  it changes every vector, so the index has to be rebuilt and the floor
  measured again.
- **On macOS a tag or a colour can miss its file**, where the path Sift
  stored and the path it is later given differ only in how an accent is
  written. Nothing normalises either. Sift has not been run on macOS, so
  this is from reading the code.
- **Two tags can look identical.** Tag names are compared byte for byte.

## Storage

```sql
chunk        (id, file_id, ord, heading, text)          -- content table
chunk_fts    USING fts5(heading, text, content='chunk', content_rowid='id')
vec          (chunk_id, file_id, dim, data BLOB)        -- unit Float32
vec_knn      USING vec0(embedding float[384] distance_metric=cosine)  -- sqlite-vec, when installed: a cache of vec
name_fts     USING fts5(name, path, tokenize='trigram') -- names and paths, kept by triggers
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
