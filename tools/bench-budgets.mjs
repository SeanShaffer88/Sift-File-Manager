// The five budgets, in one place.
//
// The headless benchmark enforces them (tools/bench-cli.mjs), the documents
// quote them (README.md, docs/BENCHMARKS.md), and tools/check-readme-bench.mjs
// fails when the three disagree. `headless` names the row `npm run bench`
// prints for a budget, where it can measure one without a browser. It is not
// always the same quantity as the row in the app's panel: docs/BENCHMARKS.md
// says how each differs.
export const BUDGETS = [
  { id: 'open', name: 'Open a 100,000-entry folder', limit: 200, unit: 'ms', headless: 'Open a 100,000-entry folder' },
  { id: 'tab', name: 'New tab in an existing window', limit: 150, unit: 'ms', headless: null },
  { id: 'menu', name: 'Build a context menu', limit: 50, unit: 'ms', headless: null },
  { id: 'memory', name: 'Memory after listing 100,000 entries', limit: 80, unit: 'MB', headless: 'Server heap after listing 100,000' },
  { id: 'frame', name: 'Frame work during background churn', limit: 8, unit: 'ms', headless: 'Paint path p99 (34 rows/frame)' },
];

/** The budget a headless row is held to. */
export function budgetForHeadless(row) {
  return BUDGETS.find((b) => b.headless === row) || null;
}
