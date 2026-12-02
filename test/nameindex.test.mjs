// Name index: deduped filename dictionary, ranked search, incremental updates.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import {
  ensureNameIndexTables,
  rebuildNameIndex,
  updateNameIndex,
  searchNames,
} from '../server/lib/nameindex.mjs';

test('rebuild dedupes repeated names and search ranks prefix matches first', async () => {
  const box = await sandbox('nameindex');
  await box.write('a/report.txt', 'one');
  await box.write('b/report.txt', 'two');
  await box.write('c/deep/report.txt', 'three');
  await box.write('a/report-final.txt', 'x');
  await box.write('a/notes.md', 'y');

  const counts = rebuildNameIndex(box.db, [box.root]);
  assert.ok(counts.entries >= 5);
  assert.ok(counts.distinctNames < counts.entries, 'distinct names fewer than entries');

  // The repeated name is stored exactly once in the dictionary.
  const dictRows = box.db
    .prepare('SELECT COUNT(*) n FROM name_dict WHERE name = ?')
    .get('report.txt').n;
  assert.equal(dictRows, 1);
  const entries = box.db
    .prepare(
      `SELECT COUNT(*) n FROM name_entry e JOIN name_dict d ON d.id = e.name_id
        WHERE d.name = ?`
    )
    .get('report.txt').n;
  assert.equal(entries, 3);

  // Substring search is case-insensitive and finds every copy.
  const hits = searchNames(box.db, 'REPORT');
  assert.equal(hits.filter((h) => h.name === 'report.txt').length, 3);
  assert.ok(hits.every((h) => typeof h.is_dir === 'boolean'));
  assert.ok(hits.every((h) => path.isAbsolute(h.path)));

  // Prefix matches rank ahead of mere substring matches.
  const ranked = searchNames(box.db, 'report');
  assert.equal(ranked[0].name, 'report.txt');
  const subOnly = searchNames(box.db, 'port');
  assert.ok(subOnly.length > 0, 'substring-only query still finds matches');

  const prefixOrder = searchNames(box.db, 'rep');
  const firstSubOnlyIdx = prefixOrder.findIndex((h) => !h.name.toLowerCase().startsWith('rep'));
  assert.equal(firstSubOnlyIdx, -1, 'all rep hits are prefix hits here');

  // A dedicated prefix-vs-substring check: 'alpha' (prefix) beats 'xalpha'.
  await box.write('a/alpha.txt', 'p');
  await box.write('a/xalpha.txt', 's');
  rebuildNameIndex(box.db, [box.root]);
  const alpha = searchNames(box.db, 'alpha');
  assert.equal(alpha[0].name, 'alpha.txt');
  assert.ok(alpha.some((h) => h.name === 'xalpha.txt'));

  await box.cleanup();
});

test('incremental update reflects a new file and a deleted file', async () => {
  const box = await sandbox('nameindex-inc');
  await box.write('keep.txt', 'k');
  const doomed = await box.write('doomed.txt', 'd');
  ensureNameIndexTables(box.db);
  rebuildNameIndex(box.db, [box.root]);
  assert.ok(searchNames(box.db, 'doomed').length === 1);

  const fresh = await box.write('fresh.txt', 'f');
  updateNameIndex(box.db, [fresh]);
  assert.equal(searchNames(box.db, 'fresh').length, 1);
  assert.equal(searchNames(box.db, 'fresh')[0].path, fresh);

  fs.rmSync(doomed);
  updateNameIndex(box.db, [doomed]);
  assert.equal(searchNames(box.db, 'doomed').length, 0);
  assert.equal(searchNames(box.db, 'keep').length, 1);

  await box.cleanup();
});

test('search honours the limit and returns nothing for an empty query', async () => {
  const box = await sandbox('nameindex-limit');
  for (let i = 0; i < 5; i++) await box.write(`d${i}/same.txt`, 'x');
  rebuildNameIndex(box.db, [box.root]);
  assert.equal(searchNames(box.db, 'same', { limit: 2 }).length, 2);
  assert.deepEqual(searchNames(box.db, ''), []);
  assert.deepEqual(searchNames(box.db, 'no-such-name-zzz'), []);
  await box.cleanup();
});
