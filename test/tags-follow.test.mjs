// Tags follow their file.
//
// Until 1.7.0 a tag was written into the file and into the database, and
// nothing kept the two in step: the database's path was never changed when a
// file moved, even when Sift moved it, and the copy in the file was never
// read. Every test here failed before lib/tagsync.mjs.
//
// The first half needs nothing from the disk: what Sift itself moves. The
// second half reads the copy in the file, and is skipped, saying so, on a
// volume that will not hold one.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import { OperationEngine } from '../server/lib/ops.mjs';
import { openDb, normKey, ensureTag, tagsForPath, tagPathOf, folderColorFor, allTags } from '../server/lib/db.mjs';
import { writeTags, readTags, parseEnvelope, readStreams } from '../server/lib/ads.mjs';
import { rekeyPaths, dropPaths, reconcile, adoptOne, deleteTag, colorsOf, under, noteCleared } from '../server/lib/tagsync.mjs';

async function engineFor(name) {
  const box = await sandbox(name);
  const ops = new OperationEngine({ db: box.db, root: box.root, dataDir: box.data });
  await ops.init();
  return { box, ops };
}

/** Tag a path the way the server does: the record, then the copy in the file. */
async function tag(db, file, tagPath, color) {
  const id = ensureTag(db, tagPath, color ? { color } : {});
  db.prepare('INSERT OR REPLACE INTO tag_assign(path_key,tag_id,assigned_at,portable) VALUES(?,?,?,0)').run(normKey(file), id, Date.now());
  const current = tagsForPath(db, file).map((t) => tagPathOf(db, t.id));
  const w = await writeTags(file, current, colorsOf(db, current));
  if (w.ok) db.prepare('UPDATE tag_assign SET portable=1 WHERE path_key=?').run(normKey(file));
  return w.ok;
}
const tagsAt = (db, file) => tagsForPath(db, file).map((t) => tagPathOf(db, t.id)).sort();
const colour = (db, dir, color) =>
  db.prepare('INSERT INTO folder_color(path_key,color,tint,created_at) VALUES(?,?,12,?)').run(normKey(dir), color, Date.now());

/** Whether this disk will hold the copy in the file at all. */
async function streamsWork(box) {
  const probe = await box.write('.probe', 'x');
  const w = await writeTags(probe, ['probe']);
  await fsp.rm(probe);
  return w.ok;
}

// ------------------------------------------------- what Sift itself moves

test('a renamed file keeps its tags', async () => {
  const { box, ops } = await engineFor('tf-rename');
  const from = await box.write('notes/draft.md', 'x');
  await tag(box.db, from, 'Work/Invoices');
  await tag(box.db, from, 'Urgent');

  const op = await ops.submit({ kind: 'rename', sources: [from], dest: 'final.md' });
  assert.equal(op.status, 'done');
  const to = path.join(box.root, 'notes/final.md');
  assert.deepEqual(tagsAt(box.db, to), ['Urgent', 'Work/Invoices'], 'the tags are at the new name');
  assert.deepEqual(tagsAt(box.db, from), [], 'and not at the old one');

  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, true);
  assert.deepEqual(tagsAt(box.db, from), ['Urgent', 'Work/Invoices'], 'undoing the rename brings them back with the name');
  assert.deepEqual(tagsAt(box.db, to), []);
  await box.cleanup();
});

test('a moved folder takes with it the tags of everything inside, its colour and its exclusion', async () => {
  const { box, ops } = await engineFor('tf-move');
  const deep = await box.write('projects/acme/reports/q3.md', 'x');
  const top = await box.write('projects/acme/readme.md', 'x');
  // Neighbours whose names begin the same way, and one with the characters a
  // LIKE pattern would trip on. None of them may be touched.
  const sibling = await box.write('projects/acme-old/readme.md', 'x');
  const odd = await box.write('projects/acme_100%/readme.md', 'x');
  await fsp.mkdir(path.join(box.root, 'archive'));
  for (const f of [deep, top, sibling, odd]) await tag(box.db, f, 'Client/Acme');
  await tag(box.db, path.join(box.root, 'projects/acme'), 'Folder');
  colour(box.db, path.join(box.root, 'projects/acme'), '#ff8800');
  colour(box.db, path.join(box.root, 'projects/acme/reports'), '#00aa55');
  box.db.prepare('INSERT INTO excluded(path_key,added_at) VALUES(?,?)').run(normKey(path.join(box.root, 'projects/acme/reports')), 1);

  const op = await ops.submit({ kind: 'move', sources: [path.join(box.root, 'projects/acme')], dest: path.join(box.root, 'archive') });
  assert.equal(op.status, 'done');
  const at = (r) => path.join(box.root, 'archive/acme', r);
  assert.deepEqual(tagsAt(box.db, at('reports/q3.md')), ['Client/Acme']);
  assert.deepEqual(tagsAt(box.db, at('readme.md')), ['Client/Acme']);
  assert.deepEqual(tagsAt(box.db, at('')), ['Folder'], 'the folder itself was tagged');
  assert.equal(folderColorFor(box.db, at(''))?.color, '#ff8800');
  assert.equal(folderColorFor(box.db, at('reports/q3.md'))?.color, '#00aa55', 'the deeper colour moved too');
  assert.deepEqual(
    box.db.prepare('SELECT path_key FROM excluded').all().map((r) => r.path_key),
    [normKey(at('reports'))]
  );
  assert.deepEqual(tagsAt(box.db, deep), [], 'nothing is left at the old place');
  assert.equal(folderColorFor(box.db, path.join(box.root, 'projects/acme')), null);
  assert.deepEqual(tagsAt(box.db, sibling), ['Client/Acme'], 'acme-old is another folder');
  assert.deepEqual(tagsAt(box.db, odd), ['Client/Acme'], 'so is acme_100%');

  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, true);
  assert.deepEqual(tagsAt(box.db, deep), ['Client/Acme']);
  assert.equal(folderColorFor(box.db, deep)?.color, '#00aa55');

  const again = await ops.redo(op.id);
  assert.equal(again.status, 'done');
  assert.deepEqual(tagsAt(box.db, at('reports/q3.md')), ['Client/Acme'], 'and redoing the move takes them again');
  await box.cleanup();
});

test('a deleted file takes its tags into the recycle area, and brings them back out', async () => {
  const { box, ops } = await engineFor('tf-trash');
  const file = await box.write('keep/contract.md', 'x');
  await tag(box.db, file, 'Legal');
  const op = await ops.submit({ kind: 'delete', sources: [file] });
  assert.equal(op.status, 'done');
  assert.deepEqual(tagsAt(box.db, file), [], 'nothing is tagged at a path where nothing is');

  // A new file under the old name is a new file.
  await box.write('keep/contract.md', 'another');
  assert.deepEqual(tagsAt(box.db, file), [], 'it does not inherit the deleted file\'s tags');
  await fsp.rm(file);

  const undo = await ops.undo(op.id);
  assert.equal(undo.fully_undone, true);
  assert.deepEqual(tagsAt(box.db, file), ['Legal'], 'restored, with its tags');

  // And the redo of that restore, which is a step and not an operation.
  const step = box.db.prepare("SELECT id FROM undo_step WHERE op_id=? AND kind='restore'").get(op.id);
  await ops.redoStep(step.id);
  assert.deepEqual(tagsAt(box.db, file), [], 'put back in the recycle area, the tags go with it');
  await box.cleanup();
});

test('a copy has the tags of the original, and undoing the copy takes them away again', async () => {
  const { box, ops } = await engineFor('tf-copy');
  const src = await box.write('a/plan.md', 'x');
  const inner = await box.write('a/sub/inner.md', 'x');
  await fsp.mkdir(path.join(box.root, 'b'));
  const carried = await tag(box.db, src, 'Plans');
  await tag(box.db, inner, 'Inner');
  colour(box.db, path.join(box.root, 'a/sub'), '#3366ff');
  box.db.prepare('INSERT INTO excluded(path_key,added_at) VALUES(?,?)').run(normKey(path.join(box.root, 'a/sub')), 1);

  // One file.
  const op = await ops.submit({ kind: 'copy', sources: [src], dest: path.join(box.root, 'b') });
  const copy = path.join(box.root, 'b/plan.md');
  assert.equal(op.status, 'done');
  assert.deepEqual(tagsAt(box.db, copy), ['Plans'], 'a tag is part of the file, and the copy is a copy of the file');
  assert.deepEqual(tagsAt(box.db, src), ['Plans'], 'the original keeps its own');
  if (carried) assert.deepEqual(parseEnvelope(await readTags(copy))?.tags, ['Plans'], 'and it is written into the copy too');

  // The copy is tagged further; the original is not touched by that.
  await tag(box.db, copy, 'Scratch');
  assert.deepEqual(tagsAt(box.db, src), ['Plans']);

  // A whole folder.
  const whole = await ops.submit({ kind: 'copy', sources: [path.join(box.root, 'a')], dest: path.join(box.root, 'b') });
  assert.equal(whole.status, 'done');
  const at = (r) => path.join(box.root, 'b/a', r);
  assert.deepEqual(tagsAt(box.db, at('plan.md')), ['Plans']);
  assert.deepEqual(tagsAt(box.db, at('sub/inner.md')), ['Inner']);
  assert.equal(folderColorFor(box.db, at('sub'))?.color, '#3366ff', 'a copied folder has the colour');
  assert.equal(folderColorFor(box.db, path.join(box.root, 'a/sub'))?.color, '#3366ff', 'and the original still has it');
  assert.deepEqual(
    box.db.prepare('SELECT path_key FROM excluded ORDER BY path_key').all().map((r) => r.path_key),
    [normKey(path.join(box.root, 'a/sub')), normKey(at('sub'))].sort(),
    'a folder kept out of the index is kept out as a copy too'
  );

  // The guard on undoing a copy is the copy's fingerprint. Writing the tags
  // into it must not look like someone having changed it since.
  const undo = await ops.undo(whole.id);
  assert.equal(undo.fully_undone, true, JSON.stringify(undo.blocked));
  assert.deepEqual(tagsAt(box.db, at('sub/inner.md')), [], 'the copy is gone, and so is its record');
  assert.equal(folderColorFor(box.db, at('sub')), null);
  assert.deepEqual(tagsAt(box.db, inner), ['Inner'], 'the original is as it was');
  assert.deepEqual(tagsAt(box.db, copy), ['Plans', 'Scratch'], 'and so is the other copy');
  await box.cleanup();
});

test('the range of "everything under a path" is exact', () => {
  const [lo, hi] = under(path.join(path.sep, 'r', 'acme'));
  const inside = (k) => k >= lo && k < hi;
  assert.ok(inside(path.join(path.sep, 'r', 'acme', 'x')));
  assert.ok(inside(path.join(path.sep, 'r', 'acme', 'x', 'y.md')));
  assert.ok(!inside(path.join(path.sep, 'r', 'acme')), 'not the path itself');
  assert.ok(!inside(path.join(path.sep, 'r', 'acme-old', 'x')));
  assert.ok(!inside(path.join(path.sep, 'r', 'acme.md')));
  assert.ok(!inside(path.join(path.sep, 'r', 'acm')));
});

test('moving onto a place the database remembers something about replaces what it remembers', async () => {
  const box = await sandbox('tf-stale');
  const a = path.join(box.root, 'a.md');
  const b = path.join(box.root, 'b.md');
  const old = ensureTag(box.db, 'Old');
  const mine = ensureTag(box.db, 'Mine');
  // b.md was tagged once and then deleted by another program: the record is stale.
  box.db.prepare('INSERT INTO tag_assign(path_key,tag_id,assigned_at,portable) VALUES(?,?,1,0)').run(normKey(b), old);
  box.db.prepare('INSERT INTO tag_assign(path_key,tag_id,assigned_at,portable) VALUES(?,?,1,0)').run(normKey(a), mine);
  assert.equal(rekeyPaths(box.db, a, b).moved, 1);
  assert.deepEqual(tagsAt(box.db, b), ['Mine'], 'what arrives brings its own tags and no others');
  assert.equal(rekeyPaths(box.db, b, b).moved, 0, 'a path renamed to itself is nothing');
  assert.equal(dropPaths(box.db, b).dropped, 1);
  assert.deepEqual(tagsAt(box.db, b), []);
  await box.cleanup();
});

// --------------------------------------------- what the file itself says

test('a file another program moved is found with its tags', async (t) => {
  const { box } = await engineFor('tf-foreign');
  if (!(await streamsWork(box))) return t.skip('this volume will not hold the copy in the file');
  const from = await box.write('inbox/scan.pdf', 'x');
  await tag(box.db, from, 'Receipts/2026', '#12ab34');
  // Not through Sift: the database is told nothing.
  await fsp.mkdir(path.join(box.root, 'filed'));
  const to = path.join(box.root, 'filed/scan-renamed.pdf');
  await fsp.rename(from, to);
  assert.deepEqual(tagsAt(box.db, to), [], 'before anything is read back, the list shows no tags');

  const r = await reconcile({ db: box.db, root: box.root });
  assert.equal(r.supported, true);
  assert.equal(r.adopted, 1);
  assert.deepEqual(tagsAt(box.db, to), ['Receipts/2026'], 'the tags are read out of the file');
  assert.equal(r.missing, 1, 'the record at the old place is counted');
  assert.deepEqual(tagsAt(box.db, from), ['Receipts/2026'], 'and left alone: nothing is forgotten unasked');

  const again = await reconcile({ db: box.db, root: box.root });
  assert.equal(again.adopted, 0, 'a second pass finds nothing new');

  const f = await reconcile({ db: box.db, root: box.root, forget: true });
  assert.equal(f.forgotten, 1);
  assert.deepEqual(tagsAt(box.db, from), [], 'forgotten when asked');
  assert.deepEqual(tagsAt(box.db, to), ['Receipts/2026']);
  await box.cleanup();
});

test('a lost database is rebuilt from the files: names, nesting, colours, and which file has which', async (t) => {
  const { box } = await engineFor('tf-lost');
  if (!(await streamsWork(box))) return t.skip('this volume will not hold the copy in the file');
  const a = await box.write('a.md', 'x');
  const b = await box.write('deep/er/b.md', 'x');
  const dir = path.join(box.root, 'deep');
  await tag(box.db, a, 'Work/Clients/Acme', '#aa0000');
  await tag(box.db, a, 'Urgent', '#00bb00');
  await tag(box.db, b, 'Work/Clients/Acme');
  await tag(box.db, dir, 'Urgent');
  box.db.close();

  // The database is gone. A new, empty one.
  const fresh = openDb(path.join(box.data, 'another.db'));
  assert.equal(allTags(fresh).length, 0);
  const r = await reconcile({ db: fresh, root: box.root });
  assert.equal(r.adopted, 3, 'two files and a folder');
  assert.deepEqual(tagsAt(fresh, a), ['Urgent', 'Work/Clients/Acme']);
  assert.deepEqual(tagsAt(fresh, b), ['Work/Clients/Acme']);
  assert.deepEqual(tagsAt(fresh, dir), ['Urgent']);
  const byPath = new Map(allTags(fresh).map((x) => [x.path, x]));
  assert.deepEqual([...byPath.keys()].sort(), ['Urgent', 'Work', 'Work/Clients', 'Work/Clients/Acme'], 'the tree is whole, ancestors and all');
  assert.equal(byPath.get('Work/Clients/Acme').color, '#aa0000', 'a tag has the colour the files remember');
  assert.equal(byPath.get('Urgent').color, '#00bb00');
  assert.equal(r.created_tags, 4);
  fresh.close();
  box.db = openDb(box.dbFile);
  await box.cleanup();
});

test('a tag that is in the database keeps the database\'s colour', async (t) => {
  const { box } = await engineFor('tf-colour');
  if (!(await streamsWork(box))) return t.skip('this volume will not hold the copy in the file');
  const a = await box.write('a.md', 'x');
  await tag(box.db, a, 'Blue', '#0000ff');
  // The colour is changed after the file was written, and the record of the
  // file is lost. What comes back must not repaint the tag.
  box.db.prepare("UPDATE tag SET color='#123456' WHERE name='Blue'").run();
  box.db.prepare('DELETE FROM tag_assign').run();
  // In the same pass a tag the database has never heard of, which does take
  // its colour from the file.
  await writeTags(await box.write('b.md', 'x'), ['Fresh'], { Fresh: '#00ff00' });
  const r = await reconcile({ db: box.db, root: box.root });
  assert.equal(r.adopted, 2);
  assert.equal(r.created_tags, 1);
  assert.equal(allTags(box.db).find((x) => x.path === 'Blue').color, '#123456');
  assert.equal(allTags(box.db).find((x) => x.path === 'Fresh').color, '#00ff00');
  await box.cleanup();
});

test('a file that lost its own copy, as an editor\'s save can do, is given it again', async (t) => {
  const { box } = await engineFor('tf-repair');
  if (!(await streamsWork(box))) return t.skip('this volume will not hold the copy in the file');
  const file = await box.write('doc.md', 'one');
  await tag(box.db, file, 'Keep');
  // Save by writing a new file and renaming it over the old one.
  const tmp = file + '.tmp';
  await fsp.writeFile(tmp, 'two');
  await fsp.rename(tmp, file);
  assert.equal(await readTags(file), null, 'the new file carries nothing');
  assert.deepEqual(tagsAt(box.db, file), ['Keep'], 'the database still knows, by the path');

  const r = await reconcile({ db: box.db, root: box.root });
  assert.equal(r.repaired, 1);
  assert.deepEqual(parseEnvelope(await readTags(file)).tags, ['Keep'], 'and the file carries it again');
  assert.equal((await reconcile({ db: box.db, root: box.root })).repaired, 0, 'once');
  await box.cleanup();
});

test('where the database and the file disagree, neither is changed', async (t) => {
  const { box } = await engineFor('tf-differ');
  if (!(await streamsWork(box))) return t.skip('this volume will not hold the copy in the file');
  const file = await box.write('doc.md', 'x');
  await tag(box.db, file, 'FromDatabase');
  await writeTags(file, ['FromFile']);
  const r = await reconcile({ db: box.db, root: box.root });
  assert.equal(r.differing, 1);
  assert.equal(r.adopted + r.repaired, 0);
  assert.deepEqual(tagsAt(box.db, file), ['FromDatabase']);
  assert.deepEqual(parseEnvelope(await readTags(file)).tags, ['FromFile']);
  assert.equal(allTags(box.db).some((x) => x.path === 'FromFile'), false, 'no tag is made from an argument');
  await box.cleanup();
});

test('a deleted tag stays deleted', async (t) => {
  const { box } = await engineFor('tf-delete');
  if (!(await streamsWork(box))) return t.skip('this volume will not hold the copy in the file');
  const a = await box.write('a.md', 'x');
  const b = await box.write('b.md', 'x');
  const c = await box.write('c.md', 'x');
  await tag(box.db, a, 'Temp/Draft');
  await tag(box.db, a, 'Stays');
  await tag(box.db, b, 'Temp');
  // c carries the tag in the file only, as a file would that was moved in by
  // another program and has not been read yet. Deleting cannot reach it.
  await writeTags(c, ['Temp/Draft', 'Stays']);

  const id = allTags(box.db).find((x) => x.path === 'Temp').id;
  const d = await deleteTag(box.db, id);
  assert.equal(d.files, 2, 'the two files the database knew of');
  assert.deepEqual(allTags(box.db).map((x) => x.path), ['Stays'], 'the tag and the one under it are gone');
  assert.deepEqual(parseEnvelope(await readTags(a)).tags, ['Stays'], 'the file was written again without it');
  assert.deepEqual(parseEnvelope(await readTags(b)).tags, []);

  const r = await reconcile({ db: box.db, root: box.root });
  assert.deepEqual(allTags(box.db).map((x) => x.path), ['Stays'], 'reading the files back does not bring it back');
  assert.deepEqual(tagsAt(box.db, c), ['Stays'], 'the file it could not reach gives up the tag it still names');
  assert.equal(r.adopted, 1);

  // Made again on purpose, it is a tag like any other.
  await new Promise((resolve) => setTimeout(resolve, 5));
  const d2 = await box.write('d.md', 'x');
  await writeTags(d2, ['Temp/Draft']);
  await reconcile({ db: box.db, root: box.root });
  assert.deepEqual(tagsAt(box.db, d2), ['Temp/Draft'], 'a copy written after the deletion counts');
  await box.cleanup();
});

test('a tag taken off a file whose own copy could not be changed does not come back', async (t) => {
  const { box } = await engineFor('tf-cleared');
  if (!(await streamsWork(box))) return t.skip('this volume will not hold the copy in the file');
  const file = await box.write('open-in-word.docx', 'x');
  const still = await box.write('two-tags.md', 'x');
  await tag(box.db, file, 'Draft');
  await tag(box.db, still, 'Draft');
  await tag(box.db, still, 'Keep');
  // Both have a tag taken off while the file cannot be written to: the
  // database changes, and the copy in the file stays as it was.
  const draft = allTags(box.db).find((x) => x.path === 'Draft').id;
  box.db.prepare('DELETE FROM tag_assign WHERE tag_id = ?').run(draft);
  box.db.prepare('UPDATE tag_assign SET portable = 0 WHERE path_key = ?').run(normKey(still));
  noteCleared(box.db, file);
  assert.deepEqual(parseEnvelope(await readTags(file)).tags, ['Draft'], 'the file still says Draft');

  await fsp.chmod(file, 0o444);
  await fsp.chmod(still, 0o444);
  const locked = !(await writeTags(file, ['probe'])).ok;
  if (locked) {
    const r1 = await reconcile({ db: box.db, root: box.root });
    assert.equal(r1.adopted, 0, 'the stale copy is not read back as news');
    assert.deepEqual(tagsAt(box.db, file), []);
    assert.deepEqual(tagsAt(box.db, still), ['Keep']);
    assert.equal(r1.differing, 0, 'and it is not an argument: the database knows the file is the stale one');
    assert.equal(r1.repair_failed, 2, 'it tried to put both copies right and could not');
    await fsp.chmod(file, 0o644);
    await fsp.chmod(still, 0o644);
  } else {
    // Running as a user no permission stops: the first half cannot be shown.
    await fsp.chmod(file, 0o644);
    await fsp.chmod(still, 0o644);
    await writeTags(file, ['Draft']);
  }

  const r2 = await reconcile({ db: box.db, root: box.root });
  assert.equal(r2.adopted, 0);
  assert.equal(r2.repaired, 2, 'once the files can be written, their copies are put right');
  assert.deepEqual(parseEnvelope(await readTags(file)).tags, []);
  assert.deepEqual(parseEnvelope(await readTags(still)).tags, ['Keep']);
  assert.deepEqual(tagsAt(box.db, file), []);
  const r3 = await reconcile({ db: box.db, root: box.root });
  assert.equal(r3.repaired + r3.adopted + r3.differing, 0, 'and that is the end of it');

  // A file that arrives later at that path, carrying tags, is another file.
  await new Promise((resolve) => setTimeout(resolve, 5));
  await writeTags(file, ['Arrived']);
  assert.equal((await reconcile({ db: box.db, root: box.root })).adopted, 1);
  assert.deepEqual(tagsAt(box.db, file), ['Arrived']);
  await box.cleanup();
});

test('a file being looked at is read on the spot', async (t) => {
  const { box } = await engineFor('tf-one');
  if (!(await streamsWork(box))) return t.skip('this volume will not hold the copy in the file');
  const file = await box.write('one.md', 'x');
  await writeTags(file, ['Seen/Once'], { 'Seen/Once': '#abcdef' });
  assert.equal((await adoptOne(box.db, file)).adopted, 1);
  assert.deepEqual(tagsAt(box.db, file), ['Seen/Once']);
  assert.equal(allTags(box.db).find((x) => x.path === 'Seen/Once').color, '#abcdef');
  assert.equal((await adoptOne(box.db, file)).adopted, 0, 'and only once');
  assert.equal((await adoptOne(box.db, path.join(box.root, 'no-such-file'))).adopted, 0, 'a file that is not there is not an error');
  await box.cleanup();
});

test('a move to another volume writes the file\'s copy again where it lands', async (t) => {
  const { box, ops } = await engineFor('tf-exdev');
  if (!(await streamsWork(box))) return t.skip('this volume will not hold the copy in the file');
  const from = await box.write('here/big.md', 'payload');
  await fsp.mkdir(path.join(box.root, 'there'));
  await tag(box.db, from, 'Travels');
  // Between two volumes a rename is refused and the move becomes a copy and a
  // delete. A copy does not carry the stream, so the file would arrive bare.
  ops._renamePath = async () => {
    throw Object.assign(new Error('cross-device link not permitted'), { code: 'EXDEV' });
  };
  const op = await ops.submit({ kind: 'move', sources: [from], dest: path.join(box.root, 'there') });
  assert.equal(op.status, 'done');
  const to = path.join(box.root, 'there/big.md');
  assert.equal(fs.existsSync(from), false);
  assert.deepEqual(tagsAt(box.db, to), ['Travels']);
  assert.deepEqual(parseEnvelope(await readTags(to))?.tags, ['Travels'], 'the copy in the file was written again');
  await box.cleanup();
});

test('the pass over a tree stays out of .git and out of what it is told to skip, and reads folders too', async (t) => {
  const { box } = await engineFor('tf-walk');
  if (!(await streamsWork(box))) return t.skip('this volume will not hold the copy in the file');
  for (const rel of ['a.md', '.git/objects/x', 'skipped/y.md', 'dir/z é.md']) {
    await writeTags(await box.write(rel, 'x'), ['T']);
  }
  await writeTags(path.join(box.root, 'dir'), ['T']);
  const r = await readStreams(box.root, [path.join(box.root, 'skipped')]);
  assert.equal(r.supported, true);
  assert.deepEqual(
    [...r.files.keys()].map((k) => path.relative(box.root, k)).sort(),
    ['a.md', 'dir', path.join('dir', 'z é.md')]
  );
  await box.cleanup();
});

test('what a file says is read with suspicion', () => {
  assert.equal(parseEnvelope('not json'), null);
  assert.equal(parseEnvelope('{"tags":"all of them"}'), null);
  assert.equal(parseEnvelope(null), null);
  const e = parseEnvelope({ v: 1, at: 7, tags: ['A/B', ' A / B ', '', 3, 'x'.repeat(600)], colors: { 'A/B': '#fff', C: 'red; background:url(x)' } });
  assert.deepEqual(e.tags, ['A/B'], 'one of each, trimmed, strings only, of a sane length');
  assert.deepEqual(e.colors, { 'A/B': '#fff' }, 'a colour is a hex colour or it is nothing');
  assert.equal(e.at, 7);
  assert.equal(parseEnvelope({ tags: Array.from({ length: 500 }, (_, i) => `t${i}`) }).tags.length, 64);
});
