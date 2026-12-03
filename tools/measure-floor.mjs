// Measure the cosine floor of the active encoder, over the index as it stands.
//
// The floor decides whether a semantic hit is called confident or weak, and it
// is a property of the encoder, not of the corpus (docs/SEARCH.md). When an
// encoder is swapped in, this is how its number gets measured rather than
// guessed: index a corpus with real matches and real absences, run this, and
// set the profile's `floor` in embed.mjs between where the paraphrase queries
// bottom out and where the no-answer queries top out.
//
//   npm run measure:floor            # the queries SEARCH.md used
//   SIFT_FLOOR_QUERIES="a,b|no answer x" npm run measure:floor
//
// `SIFT_FLOOR_QUERIES` syntax: queries separated by `|`; a query prefixed with
// `?` is declared to have no answer in the corpus.
import { openDb } from '../server/lib/db.mjs';
import { activeEncoder } from '../server/lib/embed.mjs';
import { fromBlob, dot } from '../server/lib/chunk.mjs';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const DATA = process.env.SIFT_DATA ? path.resolve(process.env.SIFT_DATA) : path.join(HERE, '..', '.siftdata');
const DB = path.join(DATA, 'sift.db');

const DEFAULT = [
  ['sparse attention', false],
  ['the paper about sparse attention', false],
  ['why is undo dangerous', false],
  ['quantum chromodynamics lattice', true],
  ['inexpensive explorer', true],
  ['zzz qqq xxxx', true],
];

function queries() {
  const raw = process.env.SIFT_FLOOR_QUERIES;
  if (!raw) return DEFAULT;
  return raw.split('|').map((s) => {
    const noAnswer = s.startsWith('?');
    return [noAnswer ? s.slice(1).trim() : s.trim(), noAnswer];
  });
}

const enc = await activeEncoder();
const db = openDb(DB);
const rows = db.prepare('SELECT chunk_id, data FROM vec').all();
const vecs = rows.map((r) => ({ id: r.chunk_id, v: fromBlob(r.data) }));
console.log(`\nCosine floor measurement\n  encoder: ${enc.id}\n  chunks:  ${vecs.length.toLocaleString()}\n`);

const pct = (a, p) => {
  const s = [...a].sort((x, y) => x - y);
  return s[Math.floor(s.length * p)] ?? 0;
};

const table = [];
for (const [q, noAnswer] of queries()) {
  const qv = await enc.encode(q);
  const cos = vecs.map(({ v }) => dot(qv, v)).sort((a, b) => b - a);
  const top = cos.slice(0, Math.min(5, cos.length));
  table.push({ q, noAnswer, top: top[0] ?? 0, second: top[1] ?? 0, p5: pct(cos, 0.05), median: pct(cos, 0.5) });
}

const w = Math.max(...table.map((t) => t.q.length));
console.log('  ' + 'query'.padEnd(w) + '  kind         top     2nd     p5      median');
for (const t of table) {
  const kind = t.noAnswer ? 'no answer' : 'paraphrase';
  console.log(
    '  ' +
      t.q.padEnd(w) +
      '  ' +
      kind.padEnd(12) +
      [t.top, t.second, t.p5, t.median].map((n) => n.toFixed(3).padStart(7)).join('  ')
  );
}

const bestParaphrase = Math.min(...table.filter((t) => !t.noAnswer).map((t) => t.top));
const worstNoise = Math.max(...table.filter((t) => t.noAnswer).map((t) => t.top));
console.log(`\n  lowest top cosine among the paraphrase queries: ${bestParaphrase.toFixed(3)}`);
console.log(`  highest top cosine among the no-answer queries: ${worstNoise.toFixed(3)}`);
if (bestParaphrase > worstNoise) {
  const mid = (bestParaphrase + worstNoise) / 2;
  console.log(`  a floor between them splits the gap: ${mid.toFixed(2)}`);
  console.log('  set it as this encoder\'s `floor` in server/lib/embed.mjs.');
} else {
  console.log('  the two groups overlap: this corpus cannot separate them. Index a corpus with real matches and real absences first.');
}
if (!vecs.length) console.log('\n  (the index is empty — build one first: open the app, or the indexer worker)');
db.close();
