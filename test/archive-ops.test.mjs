import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import { OperationEngine } from '../server/lib/ops.mjs';
import { planAddress } from '../server/lib/launch.mjs';

test('archive-create and extract run through the ops queue and undo', async () => {
  const sb = await sandbox('archops');
  const engine = new OperationEngine({ db: sb.db, root: sb.root, dataDir: sb.data });
  await engine.init();
  const src = await sb.write('docs/note.txt', 'archived words');
  const zip = path.join(sb.root, 'pack.zip');
  const created = await engine.submit({ kind: 'archive-create', sources: [src], dest: zip });
  assert.equal(created.status, 'done');
  assert.ok(fs.existsSync(zip));

  const outDir = path.join(sb.root, 'out');
  const extracted = await engine.submit({ kind: 'extract', sources: [zip], dest: outDir });
  assert.equal(extracted.status, 'done');
  const found = path.join(outDir, 'note.txt');
  assert.ok(fs.existsSync(found), 'entry extracted under its archive path');
  assert.equal(await fsp.readFile(found, 'utf8'), 'archived words');

  const undone = await engine.undo(extracted.id);
  assert.equal(undone.fully_undone, true);
  assert.ok(!fs.existsSync(found), 'undo removes what the extract wrote');
  await sb.cleanup();
});

test('address plan treats a leading-slash path as root-relative', async () => {
  const sb = await sandbox('addr');
  await sb.write('Projects/a.txt', 'x');
  const plan = await planAddress('/Projects', { root: sb.root, cwd: sb.root, platform: 'linux' });
  assert.equal(plan.kind, 'place');
  assert.equal(plan.path, path.join(sb.root, 'Projects'));
  await sb.cleanup();
});
