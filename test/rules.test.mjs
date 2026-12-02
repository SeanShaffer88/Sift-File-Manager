// Organizing rules: CRUD defaults, condition matching, dry run, apply + undo.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import { OperationEngine } from '../server/lib/ops.mjs';
import {
  ensureRulesTables,
  createRule,
  listRules,
  deleteRule,
  setRuleEnabled,
  matchRuleConditions,
  dryRunRule,
  applyRule,
} from '../server/lib/rules.mjs';

async function engineFor(name) {
  const box = await sandbox(name);
  const ops = new OperationEngine({ db: box.db, root: box.root, dataDir: box.data });
  await ops.init();
  return { box, ops };
}

test('a rule is created disabled by default; enable and delete work', async () => {
  const { box } = await engineFor('rules-crud');
  ensureRulesTables(box.db);
  const rule = createRule(box.db, {
    name: 'pdfs away',
    conditions: { ext: 'pdf' },
    action: { type: 'move', destDir: '/elsewhere' },
  });
  assert.equal(rule.enabled, false, 'auto-run is OFF by default');
  assert.equal(rule.conditions.ext, 'pdf');
  assert.equal(listRules(box.db).length, 1);
  const on = setRuleEnabled(box.db, rule.id, true);
  assert.equal(on.enabled, true);
  const off = setRuleEnabled(box.db, rule.id, false);
  assert.equal(off.enabled, false);
  assert.equal(deleteRule(box.db, rule.id).ok, true);
  assert.equal(listRules(box.db).length, 0);
  await box.cleanup();
});

test('condition matching: glob, ext, kind, size and age all AND together', () => {
  const now = Date.now();
  const cand = { path: '/x/Report.PDF', name: 'Report.PDF', ext: '.PDF', isDir: false, size: 5000, mtime: now - 10 * 86400000, now };
  assert.equal(matchRuleConditions({}, cand), true, 'no conditions matches everything');
  assert.equal(matchRuleConditions({ ext: 'pdf' }, cand), true, 'ext compares case- and dot-insensitively');
  assert.equal(matchRuleConditions({ ext: '.txt' }, cand), false);
  assert.equal(matchRuleConditions({ nameGlob: 'rep*' }, cand), true);
  assert.equal(matchRuleConditions({ nameGlob: '*.pdf' }, cand), true);
  assert.equal(matchRuleConditions({ nameGlob: 'inv*' }, cand), false);
  assert.equal(matchRuleConditions({ kind: 'file' }, cand), true);
  assert.equal(matchRuleConditions({ kind: 'dir' }, cand), false);
  assert.equal(matchRuleConditions({ minSize: 4096, maxSize: 8192 }, cand), true);
  assert.equal(matchRuleConditions({ minSize: 8192 }, cand), false);
  assert.equal(matchRuleConditions({ maxSize: 1024 }, cand), false);
  assert.equal(matchRuleConditions({ minAgeDays: 7 }, cand), true);
  assert.equal(matchRuleConditions({ minAgeDays: 30 }, cand), false);
  assert.equal(matchRuleConditions({ ext: 'pdf', minAgeDays: 30 }, cand), false, 'one failing condition fails the match');
});

test('dry run returns the step list and touches nothing', async () => {
  const { box } = await engineFor('rules-dry');
  await box.write('in/report.pdf', 'pdf');
  await box.write('in/notes.txt', 'txt');
  const dest = path.join(box.root, 'sorted');
  await fsp.mkdir(dest);
  const rule = createRule(box.db, {
    name: 'pdfs',
    conditions: { ext: 'pdf' },
    action: { type: 'move', destDir: dest },
  });
  const steps = await dryRunRule(box.db, rule, path.join(box.root, 'in'));
  assert.equal(steps.length, 1);
  assert.equal(steps[0].from, path.join(box.root, 'in/report.pdf'));
  assert.equal(steps[0].to, path.join(dest, 'report.pdf'));
  // Nothing moved.
  assert.equal(await fsp.readFile(path.join(box.root, 'in/report.pdf'), 'utf8'), 'pdf');
  await assert.rejects(fsp.access(path.join(dest, 'report.pdf')));
  await box.cleanup();
});

test('move-template builds the folder from {ext} and date tokens', async () => {
  const { box } = await engineFor('rules-template');
  const f = await box.write('in/photo.jpg', 'jpg');
  const when = new Date('2024-03-09T12:00:00');
  await fsp.utimes(f, when, when);
  const rule = createRule(box.db, {
    name: 'by type and month',
    conditions: { kind: 'file' },
    action: { type: 'move-template', template: '{ext}-{yyyy}-{mm}', destDir: path.join(box.root, 'lib') },
  });
  const steps = await dryRunRule(rule, path.join(box.root, 'in'));
  assert.equal(steps.length, 1);
  assert.equal(steps[0].to, path.join(box.root, 'lib', 'jpg-2024-03', 'photo.jpg'));
  await box.cleanup();
});

test('apply moves files through the engine and the run is undoable', async () => {
  const { box, ops } = await engineFor('rules-apply');
  await box.write('in/a.pdf', 'A');
  await box.write('in/b.pdf', 'B');
  await box.write('in/c.txt', 'C');
  const dest = path.join(box.root, 'pdfs');
  await fsp.mkdir(dest);
  const rule = createRule(box.db, {
    name: 'pdfs',
    conditions: { ext: 'pdf' },
    action: { type: 'move', destDir: dest },
  });
  const { steps, ops: ran } = await applyRule(ops, rule, path.join(box.root, 'in'));
  assert.equal(steps.length, 2);
  assert.equal(ran.length, 2);
  assert.equal(await fsp.readFile(path.join(dest, 'a.pdf'), 'utf8'), 'A');
  assert.equal(await fsp.readFile(path.join(box.root, 'in/c.txt'), 'utf8'), 'C', 'non-matching file stays put');
  const undo = await ops.undo(ran[0].id);
  assert.equal(undo.fully_undone, true);
  assert.equal(await fsp.readFile(path.join(box.root, 'in/a.pdf'), 'utf8'), 'A', 'undo returns the file');
  await box.cleanup();
});

test('apply with a recycle action deletes through the engine (restorable)', async () => {
  const { box, ops } = await engineFor('rules-recycle');
  await box.write('in/junk.tmp', 'junk');
  await box.write('in/keep.txt', 'keep');
  const rule = createRule(box.db, {
    name: 'tmp cleanup',
    conditions: { ext: 'tmp' },
    action: { type: 'recycle' },
  });
  const { ops: ran } = await applyRule(ops, rule, path.join(box.root, 'in'));
  assert.equal(ran.length, 1);
  assert.equal(ran[0].kind, 'delete');
  await assert.rejects(fsp.access(path.join(box.root, 'in/junk.tmp')));
  const undo = await ops.undo(ran[0].id);
  assert.equal(undo.fully_undone, true);
  assert.equal(await fsp.readFile(path.join(box.root, 'in/junk.tmp'), 'utf8'), 'junk');
  await box.cleanup();
});
