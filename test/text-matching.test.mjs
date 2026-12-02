// How text is matched: case, accents, and the two ways Unicode writes a letter.
//
// docs/SEARCH.md says what each of these does. These are the experiments it
// reports, kept as tests so that the document cannot drift from the engine.
// Some of them record a limit and not a wish: where a test says two things do
// not match, that is what the engine does today, and the day it changes the
// document changes with it.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { sandbox } from './helpers.mjs';
import { ensureTag, normKey } from '../server/lib/db.mjs';
import { encode } from '../server/lib/chunk.mjs';

/** One letter, two spellings: one code point, or a letter and a combining mark. */
const composed = (s) => s.normalize('NFC');
const decomposed = (s) => s.normalize('NFD');

function indexed(box, docs) {
  docs.forEach((text, i) => {
    const id = i + 1;
    box.db
      .prepare('INSERT INTO file_index(id,path_key,path,name,ext,size,mtime,indexed_at) VALUES(?,?,?,?,?,0,0,0)')
      .run(id, `k${id}`, `p${id}`, `n${id}`, 'md');
    box.db.prepare('INSERT INTO chunk(id,file_id,ord,heading,text) VALUES(?,?,0,?,?)').run(id, id, '', text);
    box.db.prepare('INSERT INTO chunk_fts(rowid,heading,text) VALUES(?,?,?)').run(id, '', text);
  });
  return (query) =>
    box.db
      .prepare('SELECT rowid FROM chunk_fts WHERE chunk_fts MATCH ? ORDER BY rowid')
      .all(`"${query}"`)
      .map((r) => r.rowid);
}

test('the keyword index ignores case and accents, however the accent is written', async () => {
  const box = await sandbox('text-latin');
  try {
    const find = indexed(box, [composed('résumé café Ångström'), decomposed('résumé café Ångström'), 'INVOICE Running']);
    assert.notEqual(composed('résumé'), decomposed('résumé'), 'the two spellings are different strings');
    for (const q of ['resume', 'RESUME', composed('résumé'), decomposed('résumé'), 'cafe', 'angstrom']) {
      assert.deepEqual(find(q), [1, 2], `${JSON.stringify(q)} finds both spellings`);
    }
    assert.deepEqual(find('invoice'), [3], 'case is ignored');
    assert.deepEqual(find('run'), [3], 'and endings are: "run" finds "Running"');
  } finally {
    await box.cleanup();
  }
});

test('outside Latin letters the keyword index does not join the two spellings', async () => {
  const box = await sandbox('text-other');
  try {
    const hangul = '한국어';
    const kana = 'がぎぐ';
    const find = indexed(box, [composed(hangul), decomposed(hangul), composed(kana), decomposed(kana)]);
    // A limit, recorded: a query finds the text spelled as the query is.
    assert.deepEqual(find(composed(hangul)), [1]);
    assert.deepEqual(find(decomposed(hangul)), [2]);
    assert.deepEqual(find(composed(kana)), [3]);
    assert.deepEqual(find(decomposed(kana)), [4]);
  } finally {
    await box.cleanup();
  }
});

test('the fuzzy retriever reads unaccented Latin letters and digits, and nothing else', () => {
  const same = (a, b) => assert.deepEqual([...encode(a)], [...encode(b)]);
  same('Invoice TOTAL', 'invoice total');
  // An accented letter is a gap: "résumé" is read as "r", "sum" and nothing.
  same('résumé', 'r sum');
  // Text in another script is not there at all.
  same('한국어 파일', '');
  same('ファイル report', 'report');
  assert.notDeepEqual([...encode('report')], [...encode('')], 'and what it does read makes a difference');
});

test('a tag is its name, letter for letter', async () => {
  const box = await sandbox('text-tags');
  try {
    assert.notEqual(ensureTag(box.db, 'Urgent'), ensureTag(box.db, 'urgent'), 'case makes two tags');
    assert.notEqual(
      ensureTag(box.db, composed('Café')),
      ensureTag(box.db, decomposed('Café')),
      'and so do the two spellings of one accent, which look the same on screen'
    );
    assert.equal(ensureTag(box.db, 'Urgent'), ensureTag(box.db, 'Urgent'));
  } finally {
    await box.cleanup();
  }
});

test('a path is matched as written, except for case on Windows', () => {
  assert.equal(normKey('/A/b') === normKey('/a/B'), process.platform === 'win32');
  assert.notEqual(normKey(composed('/é')), normKey(decomposed('/é')), 'the two spellings are two paths to this engine');
});
