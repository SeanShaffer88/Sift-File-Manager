// The filter bar and the places beside it: what matches, what is refused, and that a pattern which
// takes too long ends a search instead of the server.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { toSpec, validateSpec, compileSpec, matchOrder, insertAt, PRESETS, MAX_PATTERN } from '../public/js/namefilter.js';
import { findNames } from '../server/lib/find.mjs';
import { recordVisit, normaliseRecent, visitsUnder, togglePin, normalisePins, timeAgo, placeName, MAX_RECENT } from '../public/js/places.js';

const NAMES = ['Report-2026-11-24.md', 'report.txt', 'photo.PNG', 'README', 'notes.md', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab'];
const ALL = Uint32Array.from(NAMES.map((_, i) => i));
const pick = (spec) => [...matchOrder(NAMES, ALL, spec)].map((i) => NAMES[i]);

test('plain text matches anywhere in the name, ignoring case unless asked', () => {
  assert.deepEqual(pick('report'), ['Report-2026-11-24.md', 'report.txt']);
  assert.deepEqual(pick({ text: 'report', caseSensitive: true }), ['report.txt']);
  // A plain filter is plain: a dot is a dot.
  assert.deepEqual(pick({ text: '.md' }), ['Report-2026-11-24.md', 'notes.md']);
  assert.equal(matchOrder(NAMES, ALL, ''), ALL, 'nothing typed filters nothing');
});

test('a regular expression is tested against the name, with case as asked', () => {
  assert.deepEqual(pick({ text: '\\d{4}-\\d{2}-\\d{2}', regex: true }), ['Report-2026-11-24.md']);
  assert.deepEqual(pick({ text: '\\.png$', regex: true }), ['photo.PNG']);
  assert.deepEqual(pick({ text: '\\.png$', regex: true, caseSensitive: true }), []);
  assert.deepEqual(pick({ text: '^[^.]+$', regex: true }), ['README', 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab']);
});

test('a pattern that does not compile is refused with a reason a person can read', () => {
  const v = validateSpec({ text: '(unclosed', regex: true });
  assert.equal(v.ok, false);
  assert.match(v.error, /^[A-Z]/);
  assert.ok(!v.error.includes('/(unclosed/'), 'the pattern is not repeated back');
  assert.equal(validateSpec({ text: '(unclosed' }).ok, true, 'as plain text it is fine');
  assert.equal(validateSpec({ text: 'x'.repeat(MAX_PATTERN + 1) }).ok, false);
  assert.throws(() => compileSpec({ text: '[', regex: true }));
});

test('every quick-insert entry is a pattern that compiles', () => {
  for (const p of PRESETS) assert.equal(validateSpec({ text: p.insert, regex: true }).ok, true, p.label);
});

test('quick insert goes in at the cursor, and over a selection', () => {
  assert.deepEqual(insertAt('ab', 1, 1, 'X'), { value: 'aXb', caret: 2 });
  assert.deepEqual(insertAt('abc', 1, 2, 'X'), { value: 'aXc', caret: 2 });
  assert.deepEqual(insertAt('', 0, 0, '\\b\\b', 2), { value: '\\b\\b', caret: 2 });
  assert.equal(toSpec('x').regex, false);
});

// -------------------------------------------------------------- below a folder

function tree() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-find-'));
  const w = (rel, body = 'x') => {
    fs.mkdirSync(path.dirname(path.join(dir, rel)), { recursive: true });
    fs.writeFileSync(path.join(dir, rel), body);
  };
  w('a/invoice-1.md');
  w('a/b/invoice-2.md');
  w('a/b/c/notes.txt');
  w('.hidden/invoice-3.md');
  w('node_modules/pkg/invoice-4.md');
  w('trash/invoice-5.md');
  return dir;
}

test('a find below a folder walks its subfolders, and not what it is told to skip', async (t) => {
  const dir = tree();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const out = await findNames({ dir, spec: { text: 'invoice' }, skip: [path.join(dir, 'trash')] });
  assert.deepEqual(out.hits.map((h) => h.name).sort(), ['invoice-1.md', 'invoice-2.md']);
  assert.equal(out.truncated, false);
  const dirs = await findNames({ dir, spec: { text: '^b$', regex: true } });
  assert.deepEqual(dirs.hits.map((h) => [h.name, h.is_dir]), [['b', true]]);
  const hidden = await findNames({ dir, spec: { text: 'invoice-3' }, showHidden: true });
  assert.equal(hidden.hits.length, 1, 'dot names when they are shown');
});

test('a find stops at its limit and says so', async (t) => {
  const dir = tree();
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const out = await findNames({ dir, spec: { text: '.' }, limit: 2 });
  assert.equal(out.hits.length, 2);
  assert.equal(out.truncated, true);
});

test('a bad pattern is a 400 before any worker starts', async () => {
  await assert.rejects(findNames({ dir: os.tmpdir(), spec: { text: '(', regex: true } }), (e) => e.status === 400);
});

test('a pattern that takes too long ends the find, not the server', async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-find-slow-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  // Exponential on this name: (a+)+ has to try every way of splitting the a's.
  fs.writeFileSync(path.join(dir, `${'a'.repeat(40)}!`), '');
  const t0 = Date.now();
  let ticks = 0;
  const timer = setInterval(() => ticks++, 50);
  const out = await findNames({ dir, spec: { text: '^(a+)+$', regex: true }, deadlineMs: 300 });
  clearInterval(timer);
  assert.equal(out.timedOut, true);
  assert.equal(out.stuck, true);
  assert.ok(Date.now() - t0 < 5000, 'ended at its deadline');
  assert.ok(ticks >= 10, `this thread kept running meanwhile (${ticks} ticks)`);
});

// ------------------------------------------------------------------- places

test('a visit goes to the top of the recent folders, once', () => {
  let r = [];
  r = recordVisit(r, '/a', 1);
  r = recordVisit(r, '/b', 2);
  r = recordVisit(r, '/a', 3);
  assert.deepEqual(r, [{ rel: '/a', at: 3 }, { rel: '/b', at: 2 }]);
  for (let i = 0; i < MAX_RECENT + 5; i++) r = recordVisit(r, `/f${i}`, 10 + i);
  assert.equal(r.length, MAX_RECENT);
  assert.deepEqual(normaliseRecent([{ rel: 'x', at: 1 }, null, { rel: '/y', at: 'no' }]), [], 'what was stored badly is dropped');
});

test('the visits under one folder are its own and its descendants', () => {
  const r = [{ rel: '/Clients/Acme', at: 3 }, { rel: '/Clients', at: 2 }, { rel: '/ClientsOld', at: 1 }, { rel: '/Design', at: 4 }];
  assert.deepEqual(visitsUnder(r, '/Clients').map((v) => v.rel), ['/Clients/Acme', '/Clients']);
  assert.equal(visitsUnder(r, '/').length, 4);
});

test('pins toggle and keep their order', () => {
  let p = togglePin([], '/a');
  p = togglePin(p, '/b');
  assert.deepEqual(p, ['/a', '/b']);
  assert.deepEqual(togglePin(p, '/a'), ['/b']);
  assert.deepEqual(normalisePins(['/a', '/a', 3, 'rel']), ['/a']);
});

test('times read as a person would say them', () => {
  const now = Date.UTC(2026, 11, 2, 12);
  assert.equal(timeAgo(now - 10e3, now), 'just now');
  assert.equal(timeAgo(now - 5 * 60e3, now), '5 min ago');
  assert.equal(timeAgo(now - 3 * 3600e3, now), '3 h ago');
  assert.equal(timeAgo(now - 26 * 3600e3, now), 'yesterday');
  assert.equal(timeAgo(now - 4 * 86400e3, now), '4 days ago');
  assert.match(timeAgo(now - 40 * 86400e3, now), /^2026-10-\d\d$/);
  assert.equal(placeName('/Clients/Acme'), 'Acme');
  assert.equal(placeName('/', 'workspace'), 'workspace');
});

test('a find that is no longer wanted stops at once, with its worker', async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-find-abort-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  fs.writeFileSync(path.join(dir, `${'a'.repeat(40)}!`), '');
  // Stuck in one test of the pattern, which only ending the worker can stop.
  const stop = new AbortController();
  const t0 = Date.now();
  const running = findNames({ dir, spec: { text: '^(a+)+$', regex: true }, deadlineMs: 10000, signal: stop.signal });
  setTimeout(() => stop.abort(), 150);
  await assert.rejects(running, (e) => e.aborted === true && e.status === 499);
  assert.ok(Date.now() - t0 < 2000, `stopped when asked, not at its deadline (${Date.now() - t0} ms)`);
  // Asked after it was stopped already: no worker is started at all.
  await assert.rejects(findNames({ dir, spec: { text: 'a' }, signal: stop.signal }), (e) => e.aborted === true);
});
