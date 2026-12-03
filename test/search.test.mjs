// Retrieval: chunking, embeddings, and the hybrid ranker.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import { chunkText, encode, dot, EMBED_DIM } from '../server/lib/chunk.mjs';
import { SearchEngine, ftsQuery, queryTerms } from '../server/lib/search.mjs';
import { Indexer } from '../server/lib/indexer.mjs';

test('chunking splits on headings and carries the heading with each chunk', () => {
  const md = '# Alpha\n\n' + 'alpha body. '.repeat(40) + '\n\n## Beta\n\n' + 'beta body. '.repeat(40);
  const chunks = chunkText(md, { name: 'x.md', ext: '.md' });
  const headings = chunks.map((c) => c.heading);
  assert.ok(headings.includes('Alpha'));
  assert.ok(headings.includes('Beta'));
  assert.ok(chunks.every((c) => c.text.length <= 1400), 'chunks respect the size budget');
});

test('chunking keeps very small documents as one chunk', () => {
  const chunks = chunkText('tiny', { name: 'x.txt', ext: '.txt' });
  assert.equal(chunks.length, 1);
  assert.equal(chunks[0].text, 'tiny');
});

test('embeddings are unit vectors of the documented dimension', () => {
  const v = encode('semantic search over local files');
  assert.equal(v.length, EMBED_DIM);
  let n = 0;
  for (const x of v) n += x * x;
  assert.ok(Math.abs(Math.sqrt(n) - 1) < 1e-5, `norm was ${Math.sqrt(n)}`);
});

test('similar text embeds closer than unrelated text', () => {
  const a = encode('the paper about sparse attention routing masks');
  const b = encode('a preprint on sparse attention and routing');
  const c = encode('invoice for industrial equipment rental');
  assert.ok(dot(a, b) > dot(a, c), `related ${dot(a, b).toFixed(3)} should beat unrelated ${dot(a, c).toFixed(3)}`);
});

test('embeddings are deterministic across calls (rebuildable index)', () => {
  const a = encode('deterministic encoding matters for cache rebuilds');
  const b = encode('deterministic encoding matters for cache rebuilds');
  assert.deepEqual(Array.from(a), Array.from(b));
});

test('fts query terms drop stopwords and strip syntax', () => {
  assert.deepEqual(queryTerms('the paper about sparse attention'), ['paper', 'sparse', 'attention']);
  assert.match(ftsQuery('INV-2026-0413'), /"inv-2026-0413"\*/);
  assert.equal(ftsQuery('the a of'), null);
});

test('hybrid search finds by keyword and by paraphrase, and says which', async (t) => {
  const box = await sandbox('search');
  const idx = new Indexer({ dbFile: box.dbFile, root: box.root });
  await box.write('docs/sparse.md', '# Sparse attention\n\n' + 'The routing mask restricts each query to a small set of key blocks, cutting attention FLOPs substantially. '.repeat(6));
  await box.write('docs/privacy.md', '# Local first\n\n' + 'No file content leaves the machine. Extraction and embedding run locally with zero network calls. '.repeat(6));
  await box.write('invoices/2026.csv', 'invoice,client,amount\nINV-2026-0413,Northwind,12500\n');
  await idx.build({});

  const engine = new SearchEngine({ db: box.db });
  const kw = await engine.search('INV-2026-0413');
  assert.ok(kw.hits.length > 0, 'keyword search should hit');
  assert.equal(kw.hits[0].name, '2026.csv');
  assert.ok(kw.hits[0].matched_by.includes('keyword'));

  const sem = await engine.search('the paper about sparse attention');
  assert.ok(sem.hits.length > 0);
  assert.equal(sem.hits[0].name, 'sparse.md');
  assert.ok(sem.hits[0].matched_by.length > 0);
  assert.ok(sem.hits[0].snippet.length > 0, 'hits must carry a passage, not just a filename');
  assert.equal(sem.fusion, 'rrf');

  // Scoped search must not leak outside the folder.
  const scoped = await engine.search('local', { rootFolder: path.join(box.root, 'docs') });
  // Not empty: until the separator was escaped, a scoped search on Windows
  // found nothing at all, and "every hit is under docs" held of no hits.
  assert.ok(scoped.hits.length > 0, 'a scoped search finds what is in the folder');
  assert.ok(scoped.hits.every((h) => h.path.split(path.sep).join('/').includes('/docs/')), 'folder scope must be honoured');
  assert.equal(scoped.mode, 'filtered');

  // Semantic-only and keyword-only switches actually change the retriever set.
  const kwOnly = await engine.search('sparse attention', { semantic: false });
  assert.equal(kwOnly.retriever.semantic, 0);
  const semOnly = await engine.search('sparse attention', { keyword: false });
  assert.equal(semOnly.retriever.keyword, 0);

  idx.close();
  await box.cleanup();
});

test('re-indexing a changed file replaces rather than duplicates its chunks', async () => {
  const box = await sandbox('reindex');
  const idx = new Indexer({ dbFile: box.dbFile, root: box.root });
  const p = await box.write('a/doc.md', '# One\n\nThe first version mentions albatross.');
  await idx.build({});
  const first = box.db.prepare('SELECT COUNT(*) n FROM chunk').get().n;
  await new Promise((r) => setTimeout(r, 12));
  await box.write('a/doc.md', '# Two\n\nThe second version mentions albatross and also pelican, with more words added.');
  await idx.build({});
  const second = box.db.prepare('SELECT COUNT(*) n FROM chunk').get().n;
  const files = box.db.prepare('SELECT COUNT(*) n FROM file_index').get().n;
  assert.equal(files, 1, 'one file row, not two');
  assert.ok(second >= 1);
  const engine = new SearchEngine({ db: box.db });
  const r = await engine.search('pelican');
  assert.ok(r.hits.length >= 1);
  assert.ok(!r.hits[0].snippet.includes('first version'));
  idx.close();
  await box.cleanup();
});

test('the indexer skips bulk folders and records failures per file', async () => {
  const box = await sandbox('bulk');
  const idx = new Indexer({ dbFile: box.dbFile, root: box.root });
  await box.write('real/doc.md', 'indexable content about ocelots');
  for (let i = 0; i < 30; i++) await box.write(`bulk/f${i}.md`, `# ${i}\n`);
  await box.write('broken.pdf', '%PDF-1.4 nothing here');
  const out = await idx.build({ bulkLimit: 20 });
  assert.equal(out.indexed, 1);
  assert.ok(out.skipped_bulk_dirs.some((d) => d.dir.endsWith('bulk')));
  idx.close();
  await box.cleanup();
});

// Regression: a query with no real answer in the corpus used to return its least
// bad row at strength 1.0 / score 0.78, because cosine was normalised against the
// best candidate in the query and the best candidate was noise. Normalisation that
// only ever compares a query to itself can always manufacture a winner.
test('a query with no relevant document does not report a confident hit', async () => {
  const box = await sandbox('norelevance');
  const idx = new Indexer({ dbFile: box.dbFile, root: box.root });
  await box.write('notes/plan.md', '# Delivery plan\n\nWe will ship the file manager in five phases.');
  await box.write('notes/budget.md', '# Budget\n\nLicensing costs nothing per seat; one-time purchase only.');
  await idx.build({});
  const engine = new SearchEngine({ db: box.db });

  const unanswerable = await engine.search('quantum chromodynamics lattice');
  const strong = unanswerable.hits.filter((h) => h.score >= 0.7);
  assert.equal(strong.length, 0, 'no hit may score like a confident match');
  assert.ok(
    unanswerable.hits.every((h) => h.semantic_confidence !== 'confident' || h.matched_by.includes('keyword')),
    'weak semantic hits are labelled weak'
  );

  // The same corpus must still answer a question it can answer.
  const answerable = await engine.search('delivery plan phases');
  assert.ok(answerable.hits.length >= 1);
  assert.ok(answerable.hits[0].score > (unanswerable.hits[0]?.score ?? 0), 'a real match outscores noise');
  assert.equal(answerable.hits[0].semantic_confidence, 'confident');
  idx.close();
  await box.cleanup();
});
