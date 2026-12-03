// The encoder seam: what changes when the encoder changes, and what must not.
//
// docs/SEARCH.md is explicit that `encode()` is the one pluggable function and
// that vectors from different encoders are not comparable. These tests hold
// both ends of that: the default encoder is byte-for-byte the hashed one the
// index was built with, and pointing the app at a different encoder empties
// the index rather than mixing vector spaces. The MiniLM path is tested
// against a stub session — the real weights cannot be fetched in the sandbox
// that wrote this, and that honesty is recorded in minilm.mjs itself.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { openDb } from '../server/lib/db.mjs';
import { activeEncoder, encoderFloor, encoderId, ENCODERS, HASHED_ENCODER_ID, MINILM_ENCODER_ID } from '../server/lib/embed.mjs';
import { encode as encodeHashed } from '../server/lib/chunk.mjs';
import { readVocab, preTokenise, wordPiece, encodeIds, meanPool, encodeWith } from '../server/lib/minilm.mjs';

async function withEnv(env, fn) {
  const saved = { SIFT_EMBED: process.env.SIFT_EMBED, SIFT_EMBED_MODEL: process.env.SIFT_EMBED_MODEL };
  for (const [k, v] of Object.entries(env)) {
    if (v === undefined) delete process.env[k];
    else process.env[k] = v;
  }
  try {
    return await fn();
  } finally {
    for (const [k, v] of Object.entries(saved)) {
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    }
  }
}

const VOCAB = readVocab(['[UNK]', '[CLS]', '[SEP]', 'hello', 'world', '##world', 'file', '##s'].join('\n') + '\n');

test('the default encoder is the hashed one, unchanged', async () => {
  await withEnv({ SIFT_EMBED: undefined, SIFT_EMBED_MODEL: undefined }, async () => {
    const enc = await activeEncoder();
    assert.equal(enc.id, HASHED_ENCODER_ID);
    assert.equal(enc.dim, 384);
    assert.equal(enc.floor, 0.25, 'the measured floor travels with the encoder that was measured');
    const v = await enc.encode('sparse attention networks');
    assert.deepEqual(v, encodeHashed('sparse attention networks'), 'the default must be exactly what the index was built with');
  });
});

test('each encoder carries its own floor, and none is inherited', () => {
  assert.equal(ENCODERS[HASHED_ENCODER_ID].floor, 0.25);
  const floors = new Set(Object.values(ENCODERS).map((e) => e.floor));
  assert.equal(floors.size, Object.keys(ENCODERS).length, 'two encoders with one floor means one was guessed');
});

test('asking for MiniLM without a model directory is a loud error, not a silent fallback', async () => {
  await assert.rejects(
    withEnv({ SIFT_EMBED: 'minilm', SIFT_EMBED_MODEL: undefined }, () => encoderId()),
    /SIFT_EMBED_MODEL/
  );
});

test('an index opened under a different encoder is emptied, not mixed', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-embed-'));
  const file = path.join(dir, 'sift.db');
  const db = openDb(file);
  assert.equal(db.prepare("SELECT value FROM meta WHERE key='encoder_id'").get().value, HASHED_ENCODER_ID);
  // An index with rows in every table, as the indexer would have left it.
  db.prepare("INSERT INTO file_index(path_key,path,name,ext,size,mtime,chunks,chars,extractor,status,indexed_at) VALUES(?,?,?,?,?,?,?,?,?,'ok',?)").run(
    'k', '/w/a.md', 'a.md', '.md', 1, 1, 1, 10, 'markdown', Date.now()
  );
  const fid = db.prepare('SELECT id FROM file_index').get().id;
  const cid = Number(db.prepare('INSERT INTO chunk(file_id,ord,heading,text) VALUES(?,?,?,?)').run(fid, 0, 'h', 't').lastInsertRowid);
  db.prepare('INSERT INTO chunk_fts(rowid,heading,text) VALUES(?,?,?)').run(cid, 'h', 't');
  db.prepare('INSERT INTO vec(chunk_id,file_id,dim,data) VALUES(?,?,?,?)').run(cid, fid, 384, Buffer.alloc(384 * 4));
  db.close();

  // Re-open under a different encoder id — chosen by environment, loaded by
  // nobody here. openDb records the id and empties the cache tables.
  await withEnv({ SIFT_EMBED: 'minilm', SIFT_EMBED_MODEL: '/nowhere' }, () => {
    const dbm = openDb(file);
    assert.equal(dbm.prepare("SELECT value FROM meta WHERE key='encoder_id'").get().value, MINILM_ENCODER_ID);
    assert.equal(dbm.prepare('SELECT COUNT(*) AS n FROM vec').get().n, 0, 'vectors from another encoder are gone, not mixed');
    assert.equal(dbm.prepare('SELECT COUNT(*) AS n FROM chunk').get().n, 0);
    assert.equal(dbm.prepare('SELECT COUNT(*) AS n FROM file_index').get().n, 0);
    dbm.close();
  });

  // And back again: the wipe is symmetric, in whichever direction the env moves.
  const db3 = openDb(file);
  assert.equal(db3.prepare("SELECT value FROM meta WHERE key='encoder_id'").get().value, HASHED_ENCODER_ID);
  db3.close();
  fs.rmSync(dir, { recursive: true, force: true });
});

test('wordpiece: known words, continuations, unknowns, and the wrapper tokens', () => {
  assert.deepEqual(preTokenise('Hello, WORLD-file.txt!'), ['hello', 'world-file.txt']);
  assert.deepEqual(wordPiece(VOCAB, 'hello'), ['[CLS]', 'hello', '[SEP]']);
  assert.deepEqual(wordPiece(VOCAB, 'hello worlds'), ['[CLS]', 'hello', 'world', '##s', '[SEP]'], 'greedy longest match first, continuations after');
  assert.deepEqual(wordPiece(VOCAB, 'files'), ['[CLS]', 'file', '##s', '[SEP]']);
  assert.deepEqual(wordPiece(VOCAB, 'zzzq'), ['[CLS]', '[UNK]', '[SEP]']);
  const ids = encodeIds(VOCAB, 'hello');
  assert.deepEqual(ids, [1, 3, 2], 'ids come from the vocabulary line numbers');
});

test('wordpiece truncates to the model limit rather than emitting a longer sequence', () => {
  const long = Array.from({ length: 400 }, () => 'hello').join(' ');
  const pieces = wordPiece(VOCAB, long);
  assert.ok(pieces.length <= 256 + 2, `got ${pieces.length}`);
  assert.equal(pieces[0], '[CLS]');
});

test('mean pooling over the attention mask, then normalisation', () => {
  // Two attended positions and one masked-out: the mean must not count it.
  // The values are chosen so their mean is already unit length, which lets
  // the test see the pooling separately from the normalisation.
  const r = Math.SQRT2;
  const hidden = new Float32Array([r, 0, 0, 0, 0, 0, 0, r, 100, 100, 100, 100]);
  const mask = [1, 1, 0];
  const v = meanPool(hidden, mask, 4);
  assert.ok(Math.abs(v[0] - Math.SQRT1_2) < 1e-6 && Math.abs(v[3] - Math.SQRT1_2) < 1e-6, `unit vector along the mean: ${[...v]}`);
  assert.equal(v[1], 0);
  assert.equal(v[2], 0);
});

test('the stub session path produces a unit vector of the right dimension', async () => {
  const dim = 8;
  const seq = encodeIds(VOCAB, 'hello world').length;
  const data = new Float32Array(seq * dim).map((_, i) => (i % 7) - 3);
  const session = {
    run: async (feeds) => ({
      last_hidden_state: { data, dims: [1, feeds.input_ids.length, dim] },
    }),
  };
  const v = await encodeWith(session, VOCAB, 'hello world');
  assert.equal(v.length, dim);
  let norm = 0;
  for (const x of v) norm += x * x;
  assert.ok(Math.abs(norm - 1) < 1e-6, 'cosine similarity is a dot product only for unit vectors');
});

test('the minilm profile keeps the contract the rest of the pipeline relies on', () => {
  assert.equal(ENCODERS[MINILM_ENCODER_ID].dim, 384, 'the vec table and dot() do not change');
  assert.ok(ENCODERS[MINILM_ENCODER_ID].floor > 0 && ENCODERS[MINILM_ENCODER_ID].floor < 1);
});

test('the floor used by search comes from the encoder, not a constant here', () => {
  withEnv({ SIFT_EMBED: undefined }, () => {
    assert.equal(encoderFloor(), ENCODERS[HASHED_ENCODER_ID].floor);
  });
  withEnv({ SIFT_EMBED: 'minilm', SIFT_EMBED_MODEL: '/nowhere' }, () => {
    assert.equal(encoderFloor(), ENCODERS[MINILM_ENCODER_ID].floor);
  });
});
