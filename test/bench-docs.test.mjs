// The benchmark tables, held to each other and to the code.
//
// The numbers in README.md were measured, and the README says so. That is true
// of the day they were written down. tools/check-readme-bench.mjs reads the
// tables back; these tests are its first two checks, which need no run, and the
// arithmetic of the third.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkDocuments, checkRun, parseRange, parseLimit, tableWith, SLACK } from '../tools/check-readme-bench.mjs';
import { BUDGETS, budgetForHeadless } from '../tools/bench-budgets.mjs';

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const readme = fs.readFileSync(path.join(REPO, 'README.md'), 'utf8');
const benchmarks = fs.readFileSync(path.join(REPO, 'docs', 'BENCHMARKS.md'), 'utf8');

test('the README and BENCHMARKS.md give the same numbers, and the budgets are the ones enforced', () => {
  const { problems, rows, headless } = checkDocuments({ readme, benchmarks });
  assert.deepEqual(problems, []);
  assert.equal(rows.length, 5);
  assert.equal(headless.length, 3, 'three of the five can be measured without a browser');
});

test('a number changed in one place and not the other is caught', () => {
  const changed = readme.replace('**75–98 ms**', '**60–70 ms**');
  assert.notEqual(changed, readme, 'the README no longer quotes 75–98 ms: this test needs the number it quotes now');
  const { problems } = checkDocuments({ readme: changed, benchmarks });
  assert.equal(problems.length, 1);
  assert.match(problems[0], /README\.md says 60–70 ms and docs\/BENCHMARKS\.md says 75–98 ms/);
});

test('a budget changed in a document and not in the code is caught', () => {
  const changed = readme.replace('| < 200 ms |', '| < 300 ms |');
  assert.notEqual(changed, readme);
  const { problems } = checkDocuments({ readme: changed, benchmarks });
  assert.ok(problems.some((p) => /README\.md gives the budget as "< 300 ms"; the benchmark enforces < 200 ms/.test(p)), problems.join('\n'));
});

test('a range quoted as inside its budget has to be', () => {
  const both = (text) => text.replace(/5\.8–6\.2 ms p99/g, '5.8–9.5 ms p99');
  const { problems } = checkDocuments({ readme: both(readme), benchmarks: both(benchmarks) });
  assert.ok(problems.some((p) => /5\.8–9\.5 ms is quoted as inside a budget of < 8 ms, and is not/.test(p)), problems.join('\n'));
});

test('the benchmark enforces the budgets it is given, and has one for every row it prints', () => {
  const source = fs.readFileSync(path.join(REPO, 'tools', 'bench-cli.mjs'), 'utf8');
  const printed = [...source.matchAll(/budget\('([^']+)'/g)].map((m) => m[1]);
  assert.equal(printed.length, 3);
  for (const name of printed) assert.ok(budgetForHeadless(name), `no budget for the row "${name}"`);
  assert.deepEqual(
    BUDGETS.filter((b) => b.headless).map((b) => b.headless).sort(),
    [...printed].sort(),
    'the rows the benchmark prints are the rows the budgets name'
  );
  assert.ok(!/budget\('[^']+',\s*[^,]+,\s*\d+\s*,/.test(source), 'a limit written into the benchmark would be a second copy of it');
});

test('measurements and limits are read as they are written', () => {
  assert.deepEqual(parseRange('**75–98 ms**'), { low: 75, high: 98, unit: 'ms' });
  assert.deepEqual(parseRange('75–98 ms (worker 37–50 ms, 2.2 MB payload)'), { low: 75, high: 98, unit: 'ms' });
  assert.deepEqual(parseRange('11–20 MB V8 heap'), { low: 11, high: 20, unit: 'MB' });
  assert.deepEqual(parseRange('5.8–6.2 ms p99, median ~3 ms'), { low: 5.8, high: 6.2, unit: 'ms' });
  assert.deepEqual(parseRange('41 MB'), { low: 41, high: 41, unit: 'MB' });
  assert.equal(parseRange('about a second'), null);
  assert.deepEqual(parseLimit('< 8 ms p99'), { limit: 8, unit: 'ms' });
  assert.equal(parseLimit('8 ms'), null);
  const rows = tableWith('text\n\n| A | B |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n\nmore', ['A', 'B']);
  assert.deepEqual(rows, [{ A: '1', B: '2' }, { A: '3', B: '4' }]);
  assert.equal(tableWith('| A | C |\n|---|---|\n| 1 | 2 |', ['A', 'B']), null);
});

test('a run is held to the documented range, either side, and to the budget', () => {
  const headless = [
    { name: 'Open a 100,000-entry folder', limit: 200, unit: 'ms', documented: { low: 40, high: 60, unit: 'ms' } },
    { name: 'Server heap after listing 100,000', limit: 80, unit: 'MB', documented: { low: 40, high: 42, unit: 'MB' } },
  ];
  const run = (open, heap) => ({
    rows: [
      { name: 'Open a 100,000-entry folder', value: open },
      { name: 'Server heap after listing 100,000', value: heap },
    ],
  });
  const problems = (open, heap, tolerance = 50) => checkRun({ headless, run: run(open, heap), tolerance }).problems;

  assert.deepEqual(problems(50, 41), []);
  // 50% above 60 is 90, and 2 ms of slack: 92 passes, 93 does not.
  assert.deepEqual(problems(60 * 1.5 + SLACK.ms, 41), []);
  assert.match(problems(60 * 1.5 + SLACK.ms + 1, 41)[0], /Either the code got slower or the table is out of date/);
  // Much faster than the table says is also a table that is no longer true.
  assert.match(problems(10, 41)[0], /The table is out of date/);
  // Over the budget is said as that, whatever the tolerance.
  assert.match(problems(250, 41, 1000)[0], /over its budget of < 200 ms/);
  // A wider tolerance lets a different machine through.
  assert.equal(problems(150, 41).length, 1);
  assert.deepEqual(problems(150, 41, 300), []);
  // A row the run does not have is a problem, not a pass.
  assert.match(checkRun({ headless, run: { rows: [] } }).problems[0], /the run has no row/);
});
