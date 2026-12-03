// Hold the benchmark tables to each other, to the code, and to a run.
//
//   node tools/check-readme-bench.mjs                 the documents and the code agree
//   node tools/check-readme-bench.mjs --run           run `npm run bench` first, then compare
//   node tools/check-readme-bench.mjs --results FILE  compare with a run that was kept
//   node tools/check-readme-bench.mjs --tolerance 50  how far a run may be from the table, in percent
//   node tools/check-readme-bench.mjs --require-results   fail where there is no run to compare
//
// The numbers in README.md came from measuring, and the README says so. A
// table that was true when it was written goes on saying the same thing after
// the code has changed. This reads the tables back and checks three things:
//
//  1. README.md and docs/BENCHMARKS.md give the same ranges and the same
//     budgets, row for row.
//  2. Those budgets are the ones the benchmark enforces (tools/bench-budgets.mjs),
//     and every range quoted is inside its budget.
//  3. Where there is a run to compare (`npm run bench` writes one beside the
//     database), each row it measured is within the tolerance of the range
//     docs/BENCHMARKS.md gives for that row.
//
// What it cannot do is compare a run on one machine with a table measured on
// another: the third check means what it says only on the machine the table
// came from, which is why the tolerance can be widened. And two of the five
// rows need a browser, so no run here measures them at all.
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { BUDGETS } from './bench-budgets.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, '..');

/** A difference smaller than this is not drift, whatever the percentage says. */
export const SLACK = { ms: 2, MB: 5 };
export const DEFAULT_TOLERANCE = 50;

const NUMBER = String.raw`\d+(?:\.\d+)?`;
const RANGE = new RegExp(String.raw`(${NUMBER})(?:\s*[–-]\s*(${NUMBER}))?\s*(ms|MB)`);
const LIMIT = new RegExp(String.raw`<\s*(${NUMBER})\s*(ms|MB)`);

/** `75–98 ms`, `**0.1–0.2 ms**` or `41 MB` as `{ low, high, unit }`. */
export function parseRange(text) {
  const m = RANGE.exec(String(text).replace(/\*/g, ''));
  if (!m) return null;
  const low = Number(m[1]);
  const high = m[2] === undefined ? low : Number(m[2]);
  return { low, high, unit: m[3] };
}

/** `< 200 ms` as `{ limit, unit }`. */
export function parseLimit(text) {
  const m = LIMIT.exec(String(text));
  return m ? { limit: Number(m[1]), unit: m[2] } : null;
}

/**
 * The rows of the first table whose header row has every one of `headers`,
 * as objects keyed by header.
 */
export function tableWith(markdown, headers) {
  const lines = String(markdown).split('\n');
  const cells = (line) =>
    line
      .trim()
      .replace(/^\|/, '')
      .replace(/\|$/, '')
      .split('|')
      .map((c) => c.trim());
  for (let i = 0; i < lines.length; i++) {
    if (!lines[i].trim().startsWith('|')) continue;
    const head = cells(lines[i]);
    if (!headers.every((h) => head.includes(h))) continue;
    if (!/^\|?\s*:?-{3,}/.test((lines[i + 1] || '').trim())) continue;
    const rows = [];
    for (let j = i + 2; j < lines.length && lines[j].trim().startsWith('|'); j++) {
      const c = cells(lines[j]);
      rows.push(Object.fromEntries(head.map((h, k) => [h, c[k] ?? ''])));
    }
    return rows;
  }
  return null;
}

const same = (a, b) => a && b && a.low === b.low && a.high === b.high && a.unit === b.unit;
const show = (r) => (r ? (r.low === r.high ? `${r.low} ${r.unit}` : `${r.low}–${r.high} ${r.unit}`) : 'nothing readable');

/**
 * Checks 1 and 2: the documents against each other and against the code.
 * Returns `{ problems, rows, headless }`.
 */
export function checkDocuments({ readme, benchmarks, budgets = BUDGETS }) {
  const problems = [];

  const inReadme = tableWith(readme, ['Operation', 'Measured', 'Budget']);
  const methods = tableWith(benchmarks, ['#', 'Operation', 'Method', 'Budget']);
  const results = tableWith(benchmarks, ['#', 'Measured', 'Budget', 'Margin']);
  const headlessTable = tableWith(benchmarks, ['Headless row', 'On this checkout', 'Budget']);

  if (!inReadme) problems.push('README.md has no table of Operation, Measured and Budget');
  if (!methods) problems.push('docs/BENCHMARKS.md has no table of what each row measures');
  if (!results) problems.push('docs/BENCHMARKS.md has no table of results');
  if (!headlessTable) problems.push('docs/BENCHMARKS.md has no table of what the headless run prints');
  if (problems.length) return { problems, rows: [], headless: [] };

  for (const [name, table] of [
    ['README.md', inReadme],
    ['the method table in docs/BENCHMARKS.md', methods],
    ['the results table in docs/BENCHMARKS.md', results],
  ]) {
    if (table.length !== budgets.length) problems.push(`${name} has ${table.length} rows; there are ${budgets.length} budgets`);
  }

  const rows = [];
  budgets.forEach((budget, i) => {
    const a = inReadme[i];
    const b = results[i];
    const m = methods[i];
    if (!a || !b || !m) return;
    if (a.Operation !== budget.name) problems.push(`README.md row ${i + 1} is "${a.Operation}"; the budget there is "${budget.name}"`);
    if (m.Operation !== budget.name) problems.push(`docs/BENCHMARKS.md row ${i + 1} is "${m.Operation}"; the budget there is "${budget.name}"`);

    for (const [where, text] of [
      ['README.md', a.Budget],
      ['the method table in docs/BENCHMARKS.md', m.Budget],
      ['the results table in docs/BENCHMARKS.md', b.Budget],
    ]) {
      const lim = parseLimit(text);
      if (!lim || lim.limit !== budget.limit || lim.unit !== budget.unit) {
        problems.push(`${budget.name}: ${where} gives the budget as "${text}"; the benchmark enforces < ${budget.limit} ${budget.unit}`);
      }
    }

    const ra = parseRange(a.Measured);
    const rb = parseRange(b.Measured);
    if (!same(ra, rb)) {
      problems.push(`${budget.name}: README.md says ${show(ra)} and docs/BENCHMARKS.md says ${show(rb)}`);
    }
    if (ra && ra.unit !== budget.unit) problems.push(`${budget.name}: measured in ${ra.unit}, budgeted in ${budget.unit}`);
    if (ra && ra.high >= budget.limit) {
      problems.push(`${budget.name}: ${show(ra)} is quoted as inside a budget of < ${budget.limit} ${budget.unit}, and is not`);
    }
    rows.push({ ...budget, documented: ra });
  });

  const headless = [];
  const wanted = budgets.filter((b) => b.headless);
  for (const budget of wanted) {
    const row = headlessTable.find((r) => r['Headless row'] === budget.headless);
    if (!row) {
      problems.push(`docs/BENCHMARKS.md does not say what the headless run prints for "${budget.headless}"`);
      continue;
    }
    const range = parseRange(row['On this checkout']);
    const lim = parseLimit(row.Budget);
    if (!range) problems.push(`${budget.headless}: "${row['On this checkout']}" is not a measurement`);
    if (!lim || lim.limit !== budget.limit || lim.unit !== budget.unit) {
      problems.push(`${budget.headless}: docs/BENCHMARKS.md gives the budget as "${row.Budget}"; the benchmark enforces < ${budget.limit} ${budget.unit}`);
    }
    if (range && range.high >= budget.limit) {
      problems.push(`${budget.headless}: ${show(range)} is quoted as inside a budget of < ${budget.limit} ${budget.unit}, and is not`);
    }
    headless.push({ name: budget.headless, limit: budget.limit, unit: budget.unit, documented: range });
  }
  for (const row of headlessTable) {
    if (!wanted.some((b) => b.headless === row['Headless row'])) {
      problems.push(`docs/BENCHMARKS.md has a headless row "${row['Headless row']}" that the benchmark does not print`);
    }
  }
  return { problems, rows, headless };
}

/**
 * Check 3: one run against what the documents say the headless run prints.
 * `tolerance` is a percentage of the documented range's nearer end.
 */
export function checkRun({ headless, run, tolerance = DEFAULT_TOLERANCE }) {
  const problems = [];
  const lines = [];
  const factor = 1 + tolerance / 100;
  for (const doc of headless) {
    const got = (run?.rows || []).find((r) => r.name === doc.name);
    if (!got) {
      problems.push(`the run has no row "${doc.name}"`);
      continue;
    }
    if (!doc.documented) continue;
    const slack = SLACK[doc.unit] ?? 0;
    const floor = doc.documented.low / factor - slack;
    const ceiling = doc.documented.high * factor + slack;
    const verdict = got.value > ceiling ? 'slower' : got.value < floor ? 'lower' : 'within';
    lines.push(
      `  ${verdict === 'within' ? 'ok   ' : 'DRIFT'}  ${doc.name.padEnd(36)} ran ${String(got.value).padStart(8)} ${doc.unit}` +
        `   documented ${show(doc.documented)}   allowed ${floor.toFixed(2)}–${ceiling.toFixed(2)}`
    );
    if (got.value >= doc.limit) {
      problems.push(`${doc.name}: ${got.value} ${doc.unit} is over its budget of < ${doc.limit} ${doc.unit}`);
    } else if (verdict !== 'within') {
      problems.push(
        `${doc.name}: the run measured ${got.value} ${doc.unit}; docs/BENCHMARKS.md says ${show(doc.documented)}, ` +
          `and ${tolerance}% either side of that is ${floor.toFixed(2)}–${ceiling.toFixed(2)}. ` +
          (verdict === 'slower' ? 'Either the code got slower or the table is out of date.' : 'The table is out of date: measure again and write down what you find.')
      );
    }
  }
  return { problems, lines };
}

function parseArgs(argv) {
  const o = { run: false, results: null, tolerance: DEFAULT_TOLERANCE, requireResults: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--run') o.run = true;
    else if (a === '--require-results') o.requireResults = true;
    else if (a === '--results') o.results = argv[++i];
    else if (a === '--tolerance') o.tolerance = Number(argv[++i]);
    else throw new Error(`not understood: ${a}`);
  }
  if (!Number.isFinite(o.tolerance) || o.tolerance < 0) throw new Error('--tolerance takes a percentage');
  return o;
}

function main() {
  const o = parseArgs(process.argv.slice(2));
  const readme = fs.readFileSync(path.join(REPO, 'README.md'), 'utf8');
  const benchmarks = fs.readFileSync(path.join(REPO, 'docs', 'BENCHMARKS.md'), 'utf8');

  const docs = checkDocuments({ readme, benchmarks });
  const problems = [...docs.problems];
  console.log('\nBenchmark tables\n');
  for (const r of docs.rows) {
    console.log(`  ${r.name.padEnd(40)} ${show(r.documented).padStart(14)}   budget < ${r.limit} ${r.unit}`);
  }

  const data = process.env.SIFT_DATA ? path.resolve(process.env.SIFT_DATA) : path.join(REPO, '.siftdata');
  const file = o.results ? path.resolve(o.results) : path.join(data, 'bench-latest.json');
  if (o.run) {
    console.log('\n  running npm run bench…');
    const r = spawnSync(process.execPath, ['--no-warnings=ExperimentalWarning', path.join(HERE, 'bench-cli.mjs')], {
      cwd: REPO,
      encoding: 'utf8',
      env: process.env,
    });
    if (r.status !== 0) {
      process.stdout.write(r.stdout || '');
      process.stderr.write(r.stderr || '');
      problems.push('npm run bench did not pass (its output is above)');
    }
  }

  if (fs.existsSync(file)) {
    const run = JSON.parse(fs.readFileSync(file, 'utf8'));
    console.log(`\nAgainst the run of ${run.at} (${run.platform}, ${run.cpus} CPUs, Node ${run.node}), within ${o.tolerance}%\n`);
    const res = checkRun({ headless: docs.headless, run, tolerance: o.tolerance });
    for (const line of res.lines) console.log(line);
    problems.push(...res.problems);
  } else if (o.requireResults) {
    problems.push(`there is no run to compare at ${file}: npm run bench writes one`);
  } else {
    console.log(`\n  No run to compare at ${file}. \`npm run bench\` writes one; only the documents were checked.`);
  }

  if (problems.length) {
    console.log(`\n${problems.length} problem${problems.length === 1 ? '' : 's'}:\n`);
    for (const p of problems) console.log(`  - ${p}`);
    console.log('');
    process.exitCode = 1;
  } else {
    console.log('\n  The tables agree with each other, with the code, and with what was run.\n');
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (e) {
    console.error(String(e?.message || e));
    process.exitCode = 2;
  }
}
