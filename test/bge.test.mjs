// The bge-small encoder and the hybrid search around it: BERT's own
// tokeniser, CLS pooling, the query instruction, pinned model files, the
// trigram index over names and paths, and a search that goes on without the
// optional add-ons.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import {
  basicTokenise, tokenIds, clsPool, loadBge, gitBlobSha1, checkFile, bgePresent, BGE_FILES, QUERY_PREFIX, modelsDir,
} from '../server/lib/bge.mjs';
import { openDb } from '../server/lib/db.mjs';
import { ensureNameIndexTables, rebuildNameIndex, updateNameIndex, matchNamesAndPaths, searchNames } from '../server/lib/nameindex.mjs';
import { vecAvailable, knnReady } from '../server/lib/vecstore.mjs';
import { sandbox } from './helpers.mjs';
import { Indexer } from '../server/lib/indexer.mjs';
import { SearchEngine } from '../server/lib/search.mjs';

// ---------------------------------------------------------------- tokeniser

test("BERT's basic tokeniser: lowercase, accents off, punctuation and CJK split", () => {
  assert.deepEqual(basicTokenise('Hello, World!'), ['hello', ',', 'world', '!']);
  assert.deepEqual(basicTokenise('report-2026.md'), ['report', '-', '2026', '.', 'md']);
  assert.deepEqual(basicTokenise('Café naïve'), ['cafe', 'naive']);
  assert.deepEqual(basicTokenise('你好abc'), ['你', '好', 'abc']);
  assert.deepEqual(basicTokenise('a\u0000b​c\td'), ['abc', 'd'], 'control and format characters are dropped');
});

const VOCAB = new Map(['[PAD]', '[UNK]', '[CLS]', '[SEP]', 'the', 'invoice', 'in', '##voice', 'report', '.', 'md'].map((t, i) => [t, i]));

test('WordPiece: longest match first, ## continuations, [UNK], and a length limit', () => {
  assert.deepEqual(tokenIds(VOCAB, 'The invoice'), [2, 4, 5, 3]);
  assert.deepEqual(tokenIds(VOCAB, 'invoice'), [2, 5, 3]);
  assert.deepEqual(tokenIds(VOCAB, 'invoicex'), [2, 1, 3], 'a word that cannot be pieced whole is [UNK]');
  assert.deepEqual(tokenIds(VOCAB, 'report.md'), [2, 8, 9, 10, 3]);
  const long = tokenIds(VOCAB, 'the '.repeat(1000), 16);
  assert.equal(long.length, 16);
  assert.equal(long[0], 2);
  assert.equal(long[15], 3, '[SEP] is kept at the end');
});

test("the sentence is the [CLS] token's state, L2-normalised", () => {
  const hidden = Float32Array.from([3, 4, 0, /* second token */ 9, 9, 9]);
  assert.deepEqual([...clsPool(hidden, 3)].map((x) => Math.round(x * 100) / 100), [0.6, 0.8, 0]);
});

// ------------------------------------------------------------- model files

test('downloaded files are checked against their pins', () => {
  assert.equal(gitBlobSha1(Buffer.from('hello\n')), 'ce013625030ba8dba906f756967f9e9ca394464a', "as git names a file's contents");
  const body = Buffer.from('abc');
  const pin = { name: 'x', size: 3, sha256: crypto.createHash('sha256').update(body).digest('hex') };
  assert.equal(checkFile(body, pin), null);
  assert.match(checkFile(Buffer.from('abd'), pin), /SHA-256/);
  assert.match(checkFile(Buffer.from('ab'), pin), /2 bytes, expected 3/);
  assert.equal(BGE_FILES.files.find((f) => f.name === 'model_quantized.onnx').size, 34014426);
  assert.match(BGE_FILES.revision, /^[0-9a-f]{40}$/, 'a commit, not a branch that can move');
});

test('the cache folder travels with Sift, or goes where SIFT_MODELS says', () => {
  assert.equal(modelsDir({ SIFT_MODELS: path.join(os.tmpdir(), 'm') }), path.join(os.tmpdir(), 'm'));
  assert.ok(modelsDir({}).endsWith(`${path.sep}models`));
});

/** A model folder with files of the pinned sizes, and a real vocabulary in front. */
function fakeModelDir() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-bge-'));
  const vocabSize = BGE_FILES.files.find((f) => f.name === 'vocab.txt').size;
  let vocab = `${[...VOCAB.keys()].join('\n')}\n`;
  vocab += 'z'.repeat(vocabSize - Buffer.byteLength(vocab));
  fs.writeFileSync(path.join(dir, 'vocab.txt'), vocab);
  const fd = fs.openSync(path.join(dir, 'model_quantized.onnx'), 'w');
  fs.ftruncateSync(fd, BGE_FILES.files.find((f) => f.name === 'model_quantized.onnx').size);
  fs.closeSync(fd);
  return dir;
}

test('the encoder feeds the model as bge expects, and prefixes a query, not a passage', async (t) => {
  const dir = fakeModelDir();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  assert.equal(bgePresent(dir), true);
  const seen = [];
  // A stand-in for onnxruntime-node: it echoes the token count into [CLS].
  const ort = {
    Tensor: class {
      constructor(type, data, dims) {
        Object.assign(this, { type, data, dims });
      }
    },
    InferenceSession: {
      create: async (file, opts) => {
        seen.push({ file: path.basename(file), opts });
        return {
          inputNames: ['input_ids', 'attention_mask', 'token_type_ids'],
          outputNames: ['last_hidden_state'],
          run: async (feeds) => {
            seen.push(feeds);
            const n = feeds.input_ids.dims[1];
            const data = new Float32Array(n * 384);
            data[0] = n; // [CLS] says how many tokens there were
            data[1] = 1;
            return { last_hidden_state: { data, dims: [1, n, 384] } };
          },
        };
      },
    },
  };
  const enc = await loadBge(dir, { ort });
  assert.equal(enc.dim, 384);
  assert.equal(seen[0].file, 'model_quantized.onnx');
  assert.ok(seen[0].opts.intraOpNumThreads >= 1 && seen[0].opts.intraOpNumThreads <= 4, 'a few threads, not all');
  const p = await enc.encode('the invoice');
  const feeds = seen[1];
  assert.deepEqual([...feeds.input_ids.data].map(Number), [2, 4, 5, 3]);
  assert.deepEqual([...feeds.attention_mask.data].map(Number), [1, 1, 1, 1]);
  assert.deepEqual([...feeds.token_type_ids.data].map(Number), [0, 0, 0, 0]);
  assert.ok(Math.abs(Math.hypot(...p) - 1) < 1e-6, 'unit length');
  await enc.encodeQuery('the invoice');
  const q = seen[2];
  assert.ok(q.input_ids.dims[1] > 4, `a query carries the instruction: "${QUERY_PREFIX.trim()}"`);
});

test('without the model, the encoder says what to run', async () => {
  const empty = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-nobge-'));
  try {
    await assert.rejects(loadBge(empty, { ort: {} }), /npm run fetch-model/);
  } finally {
    fs.rmSync(empty, { recursive: true, force: true });
  }
});

// ----------------------------------------------- names and paths, trigrams

test('the trigram index over names and paths stays in step, and a name outranks a path', (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-tri-'));
  const db = openDb(path.join(root, 'data', 'sift.db'));
  // Closed first: Windows will not remove a folder holding an open database.
  t.after(() => {
    db.close();
    fs.rmSync(root, { recursive: true, force: true });
  });
  ensureNameIndexTables(db);
  fs.mkdirSync(path.join(root, 'Invoices', 'misc'), { recursive: true });
  fs.writeFileSync(path.join(root, 'Invoices', 'misc', 'notes.txt'), '');
  fs.writeFileSync(path.join(root, 'acme-invoice-2026.pdf'), '');
  rebuildNameIndex(db, [path.join(root, 'Invoices'), path.join(root, 'acme-invoice-2026.pdf')]);
  const hits = matchNamesAndPaths(db, ['invoice']).map((h) => path.basename(h.path));
  const at = (n) => hits.indexOf(n);
  assert.ok(at('notes.txt') >= 0, 'in a folder of the path: found too');
  assert.ok(at('acme-invoice-2026.pdf') < at('notes.txt') && at('Invoices') < at('notes.txt'), `in the name, before in the path only: ${hits.join(', ')}`);
  assert.deepEqual(searchNames(db, 'VOIC').map((h) => h.name).sort(), ['Invoices', 'acme-invoice-2026.pdf'], 'any three letters, any case, in the name');
  // Renamed away and removed: the index follows, by its triggers.
  fs.renameSync(path.join(root, 'acme-invoice-2026.pdf'), path.join(root, 'acme-bill.pdf'));
  updateNameIndex(db, [path.join(root, 'acme-invoice-2026.pdf'), path.join(root, 'acme-bill.pdf')]);
  assert.ok(!matchNamesAndPaths(db, ['invoice-2026']).length, 'the old name is gone');
  assert.equal(matchNamesAndPaths(db, ['bill']).length, 1);
  assert.deepEqual(matchNamesAndPaths(db, ['ab']), [], 'two letters are not a trigram');
  // Quotes in a query are text, not syntax.
  assert.doesNotThrow(() => matchNamesAndPaths(db, ['a"b OR x']));
});

// ------------------------------------------------------------- the search

test("search fuses a file's name with its text, and goes on without the add-ons", async (t) => {
  const box = await sandbox('bge-hybrid');
  const idx = new Indexer({ dbFile: box.dbFile, root: box.root });
  t.after(async () => {
    idx.close();
    await box.cleanup();
  });
  // Its text never says "quarterly"; its name does.
  await box.write('Finance/quarterly-forecast.md', '# Plan\n\nRevenue grows in the spring and dips after the summer.');
  await box.write('Notes/other.md', '# Other\n\nNothing about money here at all.');
  await idx.build({});
  rebuildNameIndex(box.db, [box.root]);
  const engine = new SearchEngine({ db: box.db });
  const r = await engine.search('quarterly');
  const hit = r.hits.find((h) => h.name === 'quarterly-forecast.md');
  assert.ok(hit, JSON.stringify(r.hits.map((h) => h.name)));
  assert.ok(hit.matched_by.includes('name'), JSON.stringify(hit.matched_by));
  assert.ok(r.retriever.name >= 1);
  // No sqlite-vec here (an optional add-on): the scan answered, and said so.
  if (!vecAvailable()) {
    assert.equal(r.vector_index, 'scan');
    assert.equal(knnReady(box.db), false);
  }
  assert.equal(r.encoder, 'hashed-v1', 'tests keep the built-in encoder, whatever is installed');
});
