// What listing costs above 100,000 entries.
//
//   node tools/bench-scale.mjs                 100,000 · 250,000 · 500,000 · 1,000,000
//   node tools/bench-scale.mjs 100000 2000000  the sizes given
//
// The five budgets are stated for a folder of 100,000 entries and measured
// there. This makes a folder of empty files in the system's temporary
// directory, grows it to each size in turn, and puts each through the same
// code the benchmarks use: the scan worker for the listing, and the page's own
// decoder and sort. It deletes the folder when it has finished.
//
// What it cannot see is the page: the DOM, the scroll bar, the browser's heap.
// docs/OPERATING.md says what is known about those and what is not.
import { WorkerPool, scanWorkerPath } from '../server/workers/pool.mjs';
import { decodeListing, sortOrder } from '../public/js/decode.js';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const sizes = process.argv.slice(2).map(Number).filter((n) => Number.isInteger(n) && n > 0);
if (!sizes.length) sizes.push(100_000, 250_000, 500_000, 1_000_000);
sizes.sort((a, b) => a - b);

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sift-scale-'));
const med = (a) => [...a].sort((x, y) => x - y)[Math.floor(a.length / 2)];
const mb = (n) => (n / 1048576).toFixed(1);
const WORDS = ['report', 'memo', 'scan', 'note', 'log'];
const EXTS = ['txt', 'md', 'csv'];

const pool = new WorkerPool({ file: scanWorkerPath, size: 1, workerData: { root: dir } }).start();
let made = 0;
const rows = [];
try {
  console.log(`\nListing at scale, in ${dir}\n`);
  console.log('   entries   list (ms)  in worker   payload   decode    sort   heap after');
  for (const n of sizes) {
    for (; made < n; made++) {
      const name = `doc-${String(made).padStart(7, '0')}-${WORDS[made % 5]}.${EXTS[made % 3]}`;
      fs.closeSync(fs.openSync(path.join(dir, name), 'w'));
    }
    const lists = [];
    let last;
    for (let i = 0; i < 4; i++) {
      const t0 = performance.now();
      last = await pool.call('list', { dir, metaFile: null, withMeta: true, eager: false });
      lists.push(performance.now() - t0);
    }
    if (!last.ok || last.n !== n) throw new Error(`listed ${last.n} of ${n}: ${last.error || ''}`);
    const payload = JSON.stringify(last).length;
    const decodes = [];
    const sorts = [];
    for (let i = 0; i < 3; i++) {
      const t0 = performance.now();
      const listing = decodeListing({ ...last, prefix: dir + '/', rel: '/' });
      decodes.push(performance.now() - t0);
      const t1 = performance.now();
      sortOrder(listing, 'name', 1, true);
      sorts.push(performance.now() - t1);
    }
    const heap = process.memoryUsage().heapUsed;
    const row = {
      entries: n,
      list_ms: Math.round(med(lists.slice(1))),
      worker_ms: Math.round(last.took_ms),
      payload_mb: Number(mb(payload)),
      decode_ms: Math.round(med(decodes)),
      sort_ms: Math.round(med(sorts)),
      heap_mb: Number(mb(heap)),
    };
    rows.push(row);
    console.log(
      `${n.toLocaleString().padStart(10)} ${String(row.list_ms).padStart(10)} ${String(row.worker_ms).padStart(10)} ` +
        `${(row.payload_mb + ' MB').padStart(9)} ${String(row.decode_ms).padStart(8)} ${String(row.sort_ms).padStart(7)} ${(row.heap_mb + ' MB').padStart(12)}`
    );
    last = null;
  }
  console.log(`\n  ${os.cpus().length} CPUs, Node ${process.version}, ${process.platform}. Medians of three warm runs.\n`);
} finally {
  await pool.close();
  process.stdout.write('  deleting the folder… ');
  fs.rmSync(dir, { recursive: true, force: true });
  console.log('done\n');
}
