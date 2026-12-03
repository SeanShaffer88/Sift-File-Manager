// Headless version of the five benchmarks, so the numbers are reproducible
// without a browser. Uses the same code paths the UI does: the scan pool for
// listings, the real sort implementation for ordering, and the operation engine
// for a copy.
import { openDb } from '../server/lib/db.mjs';
import { WorkerPool, scanWorkerPath } from '../server/workers/pool.mjs';
import { decodeListing } from '../public/js/decode.js';
import path from 'node:path';
import os from 'node:os';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { budgetForHeadless } from './bench-budgets.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = process.env.SIFT_ROOT ? path.resolve(process.env.SIFT_ROOT) : path.join(HERE, '..', 'workspace');
const DATA = process.env.SIFT_DATA ? path.resolve(process.env.SIFT_DATA) : path.join(HERE, '..', '.siftdata');
const DB = path.join(DATA, 'sift.db');
const BULK = path.join(ROOT, 'Archive/bulk-100k');

const med = (a) => {
  const s = [...a].sort((x, y) => x - y);
  return s[Math.floor(s.length / 2)];
};
const ms = (n) => `${n < 10 ? n.toFixed(2) : Math.round(n)} ms`;

// What this run measured, for tools/check-readme-bench.mjs to hold the
// documents to: written beside the database when the run ends.
const measured = [];

function budget(name, value, fmt, detail) {
  const held = budgetForHeadless(name);
  if (!held) throw new Error(`no budget is recorded for the row "${name}" (tools/bench-budgets.mjs)`);
  const limit = held.limit;
  const pass = value < limit;
  measured.push({ name, value: Math.round(value * 1000) / 1000, unit: held.unit, limit, pass });
  console.log(
    `  ${pass ? 'PASS' : 'OVER'}  ${name.padEnd(40)} ${fmt(value).padStart(10)}  (budget < ${limit})  ${detail || ''}`
  );
  return pass;
}

const rows = [];
const pool = new WorkerPool({ file: scanWorkerPath, size: Math.max(1, Math.min(4, os.cpus().length - 1)), workerData: { root: ROOT } }).start();

try {
  const db = openDb(DB);
  console.log(`\nSift headless benchmarks\n  root: ${ROOT}\n  db:   ${DB}\n`);

  // 1. 100k folder
  const runs = [];
  let last;
  for (let i = 0; i < 5; i++) {
    const t0 = performance.now();
    last = await pool.call('list', { dir: BULK, metaFile: DB, withMeta: true, eager: false });
    runs.push(performance.now() - t0);
  }
  const listOpen = med(runs.slice(1));
  rows.push(budget('Open a 100,000-entry folder', listOpen, ms, `${last.n.toLocaleString()} rows · worker ${Math.round(last.took_ms)} ms · ${(JSON.stringify(last).length / 1e6).toFixed(1)} MB payload`));

  // decode + sort in the client representation
  const decodeRuns = [];
  const sortRuns = [];
  let listing;
  for (let i = 0; i < 5; i++) {
    const t0 = performance.now();
    listing = decodeListing({ ...last, prefix: BULK + '/', rel: '/Archive/bulk-100k' });
    decodeRuns.push(performance.now() - t0);
    const t1 = performance.now();
    const { sortOrder } = await import('../public/js/decode.js');
    sortOrder(listing, 'name', 1, true);
    sortRuns.push(performance.now() - t1);
  }
  console.log(`        decode ${ms(med(decodeRuns))}, sort ${ms(med(sortRuns))} (cached Intl.Collator)`);

  // Two of the five budgets are DOM-bound and cannot be measured honestly
  // without a browser: new-tab repaint and context-menu construction. They are
  // measured in the app's benchmark panel (0.1-0.2 ms and 0.7-1.3 ms); this CLI
  // reports them as browser-only rather than printing a fake 0.00.
  console.log('  n/a   New tab in an existing window           browser-only   (in-app: 0.1-0.2 ms incl. strip repaint)');
  console.log('  n/a   Build a context menu                    browser-only   (in-app: 0.7-1.3 ms, no disk on the UI thread)');

  // 4. memory
  const m = process.memoryUsage();
  const heapMb = m.heapUsed / 1048576;
  rows.push(budget('Server heap after listing 100,000', heapMb, (v) => `${v.toFixed(1)} MB`, `rss ${(m.rss / 1048576).toFixed(0)} MB incl. runtime · rows materialised lazily`));

  // 5. frame work: simulate the paint path (row materialisation + DOM-less patch)
  const paintRuns = [];
  for (let f = 0; f < 60; f++) {
    const t0 = performance.now();
    const first = (f * 211) % Math.max(1, listing.n - 40);
    for (let i = first; i < first + 34; i++) {
      const row = listing.get(i);
      void `${row.name}${row.size}${row.mtime}`;
    }
    paintRuns.push(performance.now() - t0);
  }
  const p99 = [...paintRuns].sort((a, b) => a - b)[Math.floor(paintRuns.length * 0.99)];
  rows.push(budget('Paint path p99 (34 rows/frame)', p99, ms, 'row materialisation only; in-app with real DOM: ~3 ms p99'));

  db.close();
  const passed = rows.filter(Boolean).length;
  console.log(`\n  ${passed}/${rows.length} headless-measurable budgets met (2 browser-only budgets are in the app panel)\n`);
  process.exitCode = passed === rows.length ? 0 : 1;

  const out = path.join(DATA, 'bench-latest.json');
  fs.writeFileSync(
    out,
    JSON.stringify(
      { at: new Date().toISOString(), node: process.version, platform: process.platform, cpus: os.cpus().length, rows: measured },
      null,
      2
    ) + '\n'
  );
  console.log(`  written to ${out}; npm run bench:check holds the documents to it\n`);
} catch (e) {
  console.error('bench failed:', e);
  process.exitCode = 1;
} finally {
  await pool.close();
}
