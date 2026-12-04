// Navigation history, pins, the name filter, and scope (slice 1).
//
// The history model ranks by frecency but must keep the last-visit time —
// the dropdown shows when a folder was visited, not just how often. The
// name filter's contract is the important part: a regex that does not parse
// is reported, never thrown, and never empties the list it was filtering.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { sandbox } from './helpers.mjs';
import {
  recordVisit,
  recentVisits,
  visitFor,
  listPins,
  setPin,
  isPinned,
  compileNameFilter,
  filterNames,
  REGEX_SNIPPETS,
  resolveScope,
  namesInScope,
} from '../server/lib/nav.mjs';
import { rebuildNameIndex, rowsUnder } from '../server/lib/nameindex.mjs';
import { SearchEngine } from '../server/lib/search.mjs';
import { Indexer } from '../server/lib/indexer.mjs';
import { setSetting } from '../server/lib/db.mjs';

test('visits are recorded with a count and a last-visit time', async () => {
  const box = await sandbox('nav-visits');
  const a = path.join(box.root, 'Clients');
  recordVisit(box.db, a, { ts: 1000 });
  recordVisit(box.db, a, { ts: 2000 });
  const v = visitFor(box.db, a);
  assert.equal(v.visits, 2);
  assert.equal(v.last_ts, 2000, 'the timestamp is the latest visit, for the dropdown to show');
  assert.equal(visitFor(box.db, path.join(box.root, 'Never')), null);
  await box.cleanup();
});

test('recent visits rank a fresh folder above a stale frequent one, and can exclude the open folder', async () => {
  const box = await sandbox('nav-recent');
  const now = 100 * 86_400_000;
  const stale = path.join(box.root, 'Stale');
  const fresh = path.join(box.root, 'Fresh');
  for (let i = 0; i < 3; i++) recordVisit(box.db, stale, { ts: now - 40 * 86_400_000 });
  recordVisit(box.db, fresh, { ts: now - 3_600_000 });
  const recent = recentVisits(box.db, { now });
  assert.equal(recent[0].path, fresh, 'one visit an hour ago outranks three from forty days ago');
  assert.equal(recent[0].last_ts, now - 3_600_000);
  const without = recentVisits(box.db, { now, exclude: fresh });
  assert.ok(!without.some((r) => r.path === fresh), 'the folder already open is not offered back');
  await box.cleanup();
});

test('pins persist in the settings store, keep their order, and dedupe', async () => {
  const box = await sandbox('nav-pins');
  const a = path.join(box.root, 'A');
  const b = path.join(box.root, 'B');
  setPin(box.db, a, true);
  setPin(box.db, b, true);
  setPin(box.db, a, true);
  assert.deepEqual(listPins(box.db), [a, b], 'pinning twice does not duplicate or reorder');
  assert.ok(isPinned(box.db, a));
  setPin(box.db, a, false);
  assert.deepEqual(listPins(box.db), [b]);
  assert.ok(!isPinned(box.db, a));
  setSetting(box.db, 'pinned_paths', ['ok', 42, '', 'ok']);
  assert.deepEqual(listPins(box.db), ['ok'], 'bad rows in the stored list are dropped, not fatal');
  await box.cleanup();
});

test('plain filtering is the old substring behaviour, unchanged', () => {
  const { ok, matches } = filterNames(['Invoice-2026.pdf', 'notes.md', 'INVOICE-old.pdf'], 'invoice');
  assert.ok(ok);
  assert.deepEqual(matches, ['Invoice-2026.pdf', 'INVOICE-old.pdf'], 'plain mode stays case-insensitive');
  const cs = filterNames(['Invoice.pdf', 'invoice.pdf'], 'Invoice', { caseSensitive: true });
  assert.deepEqual(cs.matches, ['Invoice.pdf'], 'the case toggle applies when asked for');
});

test('regex filtering matches by pattern, and the case toggle is honoured', () => {
  const names = ['inv-2026-0413.pdf', 'inv-2025-9.pdf', 'Notes.md'];
  const digits = filterNames(names, 'inv-\\d{4}', { mode: 'regex' });
  assert.deepEqual(digits.matches, ['inv-2026-0413.pdf', 'inv-2025-9.pdf']);
  const ext = filterNames(names, '\\.pdf$', { mode: 'regex' });
  assert.equal(ext.matches.length, 2);
  const cs = filterNames(['INV-1.pdf', 'inv-2.pdf'], 'inv-', { mode: 'regex', caseSensitive: true });
  assert.deepEqual(cs.matches, ['inv-2.pdf']);
  const ci = filterNames(['INV-1.pdf', 'inv-2.pdf'], 'inv-', { mode: 'regex' });
  assert.equal(ci.matches.length, 2, 'regex mode is case-insensitive by default, like plain mode');
});

test('an invalid regex is a result, not a throw, and it does not clear the list', () => {
  const names = ['a.txt', 'b.txt'];
  let out;
  assert.doesNotThrow(() => {
    out = compileNameFilter('([', { mode: 'regex' });
  });
  assert.equal(out.ok, false);
  assert.ok(out.error && out.error.length > 0, 'the error text is there for the page to show');
  assert.deepEqual(filterNames(names, '([', { mode: 'regex' }).matches, names, 'the list stays as it was');
});

test('every quick-insert snippet is a pattern that compiles', () => {
  assert.ok(REGEX_SNIPPETS.length >= 5);
  for (const s of REGEX_SNIPPETS) {
    assert.ok(s.label && s.pattern, 'a snippet has a label and a pattern');
    assert.equal(compileNameFilter(s.pattern, { mode: 'regex' }).ok, true, `${s.label} compiles`);
  }
  const ext = REGEX_SNIPPETS.find((s) => s.label === 'File extension');
  assert.ok(compileNameFilter(ext.pattern.replace('ext', 'pdf'), { mode: 'regex' }).test('x.pdf'));
});

test('scope resolution: folder is direct-only, subfolders is the subtree, root is the whole root', async () => {
  const box = await sandbox('nav-scope');
  const folder = path.join(box.root, 'Clients');
  const rootScope = resolveScope('root', { folder, root: box.root });
  assert.equal(rootScope.rootFolder, null, 'root scope searches the whole managed root');
  const sub = resolveScope('subfolders', { folder, root: box.root });
  assert.equal(sub.rootFolder, folder);
  assert.equal(sub.directOnly, false);
  const one = resolveScope('folder', { folder, root: box.root });
  assert.equal(one.rootFolder, folder);
  assert.equal(one.directOnly, true, 'folder scope means the folder itself, not below it');
  assert.equal(resolveScope('nonsense', { folder, root: box.root }).scope, 'subfolders', 'an unknown scope falls back to the historic Ctrl+F behaviour');
  await box.cleanup();
});

test('namesInScope separates direct children from the subtree', () => {
  const root = path.resolve('/r');
  const folder = path.join(root, 'Clients');
  const rows = [
    { path: path.join(folder, 'a.txt'), name: 'a.txt' },
    { path: path.join(folder, 'Acme', 'b.txt'), name: 'b.txt' },
    { path: path.join(root, 'Other', 'c.txt'), name: 'c.txt' },
  ];
  const direct = namesInScope(rows, resolveScope('folder', { folder, root }));
  assert.deepEqual(direct.map((r) => r.name), ['a.txt']);
  const sub = namesInScope(rows, resolveScope('subfolders', { folder, root }));
  assert.deepEqual(sub.map((r) => r.name), ['a.txt', 'b.txt']);
  const all = namesInScope(rows, resolveScope('root', { folder, root }));
  assert.equal(all.length, 3);
});

test('the scoped name filter runs over the name index end to end', async () => {
  const box = await sandbox('nav-filter-e2e');
  await box.write('Clients/inv-2026.pdf', 'x');
  await box.write('Clients/Acme/inv-2025.pdf', 'x');
  await box.write('Clients/Acme/notes.md', 'x');
  rebuildNameIndex(box.db, [box.root]);
  const folder = path.join(box.root, 'Clients');
  const compiled = compileNameFilter('inv-\\d+', { mode: 'regex' });
  const run = (scope) => {
    const resolved = resolveScope(scope, { folder, root: box.root });
    const { rows } = rowsUnder(box.db, resolved.scope === 'root' ? null : resolved.under, {});
    return namesInScope(rows, resolved.scope === 'root' ? { ...resolved, under: null } : resolved).filter((r) => compiled.test(r.name));
  };
  assert.deepEqual(run('folder').map((r) => r.name), ['inv-2026.pdf'], 'folder scope: only the file in the folder itself');
  assert.deepEqual(run('subfolders').map((r) => r.name).sort(), ['inv-2025.pdf', 'inv-2026.pdf']);
  assert.equal(run('root').length, 2);
  await box.cleanup();
});

test('content search honours the folder scope directly, not just the subtree', async () => {
  const box = await sandbox('nav-search-scope');
  const idx = new Indexer({ dbFile: box.dbFile, root: box.root });
  await box.write('Clients/top.md', '# Top\n\n' + 'The quarterly ledger summary for the client folder. '.repeat(6));
  await box.write('Clients/Acme/deep.md', '# Deep\n\n' + 'The quarterly ledger summary from a subfolder. '.repeat(6));
  await idx.build({});
  const engine = new SearchEngine({ db: box.db });
  const folder = path.join(box.root, 'Clients');
  const sub = await engine.search('quarterly ledger', { rootFolder: folder });
  assert.ok(sub.hits.some((h) => h.name === 'deep.md'), 'subtree search reaches the subfolder');
  const direct = await engine.search('quarterly ledger', { rootFolder: folder, directOnly: true });
  assert.ok(direct.hits.length > 0, 'the file in the folder itself is still found');
  assert.ok(!direct.hits.some((h) => h.name === 'deep.md'), 'directOnly keeps the subfolder file out');
  idx.close(); // its own connection: Windows cannot delete the database while it is open
  await box.cleanup();
});
