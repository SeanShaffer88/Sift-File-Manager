// Tags, folder-path colours, and the metadata layer.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import { ensureTag, allTags, tagPathOf, tagsForPath, folderColorFor, normKey, setSetting, getSetting, dbStats } from '../server/lib/db.mjs';
import { writeTags, readTags, deleteTags, portabilityInfo } from '../server/lib/ads.mjs';

test('nested tags are one first-class tag with ancestors created', async () => {
  const box = await sandbox('tags');
  const id = ensureTag(box.db, 'Project/Client A/Urgent', { color: '#ff0000' });
  assert.equal(tagPathOf(box.db, id), 'Project/Client A/Urgent');
  const tags = allTags(box.db);
  const paths = tags.map((t) => t.path).sort();
  assert.deepEqual(paths, ['Project', 'Project/Client A', 'Project/Client A/Urgent']);
  const parent = tags.find((t) => t.path === 'Project');
  assert.equal(parent.children.length, 1, 'the hierarchy is materialised, not implied by strings');
  await box.cleanup();
});

test('the same tag path is idempotent', async () => {
  const box = await sandbox('tags-idem');
  const a = ensureTag(box.db, 'Alpha/Beta');
  const b = ensureTag(box.db, 'Alpha/Beta');
  assert.equal(a, b);
  assert.equal(box.db.prepare('SELECT COUNT(*) n FROM tag').get().n, 2);
  await box.cleanup();
});

test('tag assignments are per path and survive key normalisation', async () => {
  const box = await sandbox('assign');
  await box.write('docs/a.md');
  const id = ensureTag(box.db, 'Work/Reports');
  box.db
    .prepare('INSERT INTO tag_assign(path_key,tag_id,assigned_at,portable) VALUES(?,?,?,0)')
    .run(normKey(path.join(box.root, 'docs/a.md')), id, Date.now());
  const tags = tagsForPath(box.db, path.join(box.root, 'docs/a.md'));
  assert.equal(tags.length, 1);
  assert.equal(tagPathOf(box.db, tags[0].id), 'Work/Reports');
  assert.equal(tagsForPath(box.db, path.join(box.root, 'docs/b.md')).length, 0);
  await box.cleanup();
});

test('a folder colour is inherited by descendants and the deepest match wins', async () => {
  const box = await sandbox('colors');
  const now = Date.now();
  const ins = box.db.prepare('INSERT INTO folder_color(path_key,color,tint,created_at) VALUES(?,?,?,?)');
  ins.run(normKey(path.join(box.root, 'Clients')), '#00ff00', 12, now);
  ins.run(normKey(path.join(box.root, 'Clients/Acme')), '#ff0000', 20, now);

  const atParent = folderColorFor(box.db, path.join(box.root, 'Clients/Acme'));
  assert.equal(atParent.color, '#ff0000', 'the more specific colour wins');
  const deeper = folderColorFor(box.db, path.join(box.root, 'Clients/Acme/2026/q3'));
  assert.equal(deeper.color, '#ff0000', 'descendants inherit');
  const sibling = folderColorFor(box.db, path.join(box.root, 'Clients/Northwind/sub'));
  assert.equal(sibling.color, '#00ff00');
  assert.equal(folderColorFor(box.db, path.join(box.root, 'Finance')), null);
  await box.cleanup();
});

test('tags travel with the file through the portable metadata layer', async () => {
  const box = await sandbox('portable');
  const file = await box.write('docs/portable.md', 'body');
  const res = await writeTags(file, ['Project/Client A/Urgent', 'Reference']);
  if (!res.ok) {
    // Environment without xattr/ADS: the layer must say so rather than pretend.
    assert.equal(res.via, 'db');
    assert.match(res.reason, /failed|unavailable|no extended/i);
    return;
  }
  const back = await readTags(file);
  assert.deepEqual(back.tags, ['Project/Client A/Urgent', 'Reference']);
  assert.equal(back.app, 'sift');
  // Moving the file keeps the metadata with it: that is the whole point.
  await fsp.mkdir(path.join(box.root, 'moved'), { recursive: true });
  await fsp.rename(file, path.join(box.root, 'moved/portable.md'));
  const afterMove = await readTags(path.join(box.root, 'moved/portable.md'));
  assert.deepEqual(afterMove.tags, back.tags);
  assert.equal(await deleteTags(path.join(box.root, 'moved/portable.md')), true);
  assert.equal(await readTags(path.join(box.root, 'moved/portable.md')), null);
  await box.cleanup();
});

test('portability reporting is explicit about the mechanism', () => {
  const info = portabilityInfo();
  assert.ok(['NTFS Alternate Data Streams', 'extended attributes (user.sift.tags)'].includes(info.layer));
  assert.ok(['best-effort', true].includes(info.portable));
  assert.ok(info.detail.length > 20);
});

test('settings round-trip as JSON and stats are queryable', async () => {
  const box = await sandbox('settings');
  setSetting(box.db, 'layout', 'columns');
  setSetting(box.db, 'nested', { a: [1, 2] });
  assert.equal(getSetting(box.db, 'layout'), 'columns');
  assert.deepEqual(getSetting(box.db, 'nested'), { a: [1, 2] });
  assert.equal(getSetting(box.db, 'missing', 'fallback'), 'fallback');
  const stats = dbStats(box.db);
  assert.equal(stats.files, 0);
  assert.equal(stats.tags, 0);
  await box.cleanup();
});

test('the database is in WAL mode so reads never block writes', async () => {
  const box = await sandbox('wal');
  assert.equal(box.db.prepare('PRAGMA journal_mode').get().journal_mode, 'wal');
  await box.cleanup();
});
