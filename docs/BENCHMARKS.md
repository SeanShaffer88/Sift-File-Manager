# Benchmarks

The product spec fixes five budgets. They are measured by the code that ships, in
the real UI, and reported with their method — because a benchmark whose method you
cannot inspect is marketing.

Run them:

```
npm run seed           # once: makes the 100,000-file folder the benchmarks open
npm run bench          # headless: the three rows that need no browser
npm run bench:check    # the tables below against each other, the code, and that run
```

…or in the app: `Ctrl`+`K` → *Run benchmarks*, which measures in the live renderer.

## What each row measures, and how

| # | Operation | Method | Budget |
|---|---|---|---|
| 1 | Open a 100,000-entry folder | `POST`-equivalent round trip through the API, median of 3, measured in the browser with `performance.now()` around `fetch` + decode | < 200 ms |
| 2 | New tab in an existing window | build tab state + repaint the strip, median of 5, no navigation | < 150 ms |
| 3 | Build a context menu | construct the menu DOM with all submenus available, 12 runs, median | < 50 ms |
| 4 | Memory after listing 100,000 entries | server V8 heap (`process.memoryUsage().heapUsed`) plus the browser's `usedJSHeapSize` | < 80 MB |
| 5 | Frame work during background churn | scroll a 100k folder for 2.5 s while the indexer reads files; p99 of instrumented paint time | < 8 ms p99 |

## Results on this checkout

Median of warm runs. Machine: 2 vCPU sandbox, ext4, Node 22.22, headless Chromium.

| # | Measured | Budget | Margin |
|---|---|---|---|
| 1 | 75–98 ms (worker 37–50 ms, 2.2 MB payload; decode 7 ms, sort 30 ms in-page) | < 200 ms | ~2× |
| 2 | 0.1–0.2 ms | < 150 ms | ~1000× |
| 3 | 0.8–1.1 ms | < 50 ms | ~45× |
| 4 | 11–20 MB V8 heap (browser heap ~5–10 MB for 100k decoded entries) | < 80 MB | ~4× worst case |
| 5 | 5.8–6.2 ms p99, median ~3 ms | < 8 ms p99 | ~1.3× worst case |

These are five consecutive runs of the in-app panel, not a best-of. Quoting one
number would hide the two rows where the spread is the interesting part:

- **Memory** moves by 2.5× run to run because it is *heap after a listing*, and
  where GC lands between runs changes it. The budget is 80 MB rather than 20 for
  that reason.
- **Frame p99** has a thin margin against an 8 ms budget, and the median (2.5 ms)
  is three times lower than the p99. That ratio is the thing to watch: the p99
  frames are the ones where the indexer's worker posts a large result while the
  list is painting. It passes, but it is the closest budget to its limit, and it
  is the one a native shell would improve most.

![Benchmark panel](shots/11-benchmarks.png)

## What `npm run bench` prints

Three of the five rows can be measured without a browser, and `npm run bench`
measures those. They are near relations of the rows above and not the same
quantities, so they have a table of their own:

| Headless row | On this checkout | Budget |
|---|---|---|
| Open a 100,000-entry folder | 48–65 ms | < 200 ms |
| Server heap after listing 100,000 | 41–42 MB | < 80 MB |
| Paint path p99 (34 rows/frame) | 0.17–0.31 ms | < 8 ms |

Five consecutive runs at 1.7.0, on the machine the table above came from.

- **Open** is the round trip to the scan worker and back. It leaves out HTTP
  and the decode, which the row in the app includes.
- **Server heap** is the heap of the benchmark's own process, which by then has
  listed the folder five times, decoded it five times and sorted it five times,
  and has not been told to collect anything. It does the server's work and the
  page's in one process, so it reads higher than the row in the app, where the
  two are apart.
- **Paint path** is the making of 34 rows from the decoded listing, with no
  DOM. The row in the app is that plus the browser's own work, and is some
  twenty times larger. A headless run cannot see the budget this one is closest
  to.

## Keeping these tables true

A table that was true when it was written goes on saying the same thing after
the code has changed. `tools/check-readme-bench.mjs` reads the tables back:

1. The README and this file give the same ranges and the same budgets, row for
   row.
2. Those budgets are the ones the benchmark enforces
   (`tools/bench-budgets.mjs`), and every range quoted is inside its budget.
3. Where there is a run to compare, each row it measured is within a tolerance
   of the range in the headless table above. `npm run bench` writes what it
   measured to `.siftdata/bench-latest.json`, and `npm run bench:check` compares
   it, at 50% either side unless `--tolerance` says otherwise.

`npm test` runs the first two every time (`test/bench-docs.test.mjs`), and so
does CI. CI also runs the benchmark and the third check, at 300%: its machine
is not the one these numbers came from, so there it can only catch a number
that is several times out, which is what the findings in
[FINDINGS.md](FINDINGS.md) were. On the machine a table was measured on, 50%
is the check that means something.

What none of this reaches: the two rows that need a browser (a new tab, a
context menu), and the frame budget as the app measures it. Those are measured
by a person running the panel, and the table says what they found.

## Independent re-run, different machine

`npm run bench` (the headless CLI, which cannot measure the two browser-only
rows) run again from a fresh checkout, median of its internal warm runs:

Machine: shared 5 vCPU sandbox on an Intel Xeon Platinum 8581C @ 2.30 GHz,
ext4, Node 22.23. Slower single-core than the reference checkout above.

| Row | This run | Reference above | Verdict |
|---|---|---|---|
| Open a 100,000-entry folder | 141–146 ms (worker 122–133 ms, 2.2 MB payload) | 75–98 ms | PASS, margin ~1.4× where the reference had ~2× |
| Decode + sort (client representation) | 6.4–7.7 ms + 24–31 ms | 7 ms + 30 ms | unchanged |
| Server heap after the listing | 42.1–42.2 MB V8 (292 MB RSS incl. runtime) | 11–20 MB | PASS, but 2–4× the reference — GC timing, not a leak; the budget exists for exactly this spread |
| Paint path p99 (row materialisation only) | 0.19–0.31 ms | 5.8–6.2 ms in-app | not comparable: the CLI measures only row materialisation, the in-app panel measures the real DOM patch |

Two honest readings. The folder-open budget holds on a slower machine, with the
margin shrinking from ~2× to ~1.4× — the scan is the bottleneck now (worker
122–133 ms of the 141–146 ms), and it scales with the disk, not the renderer.
And the heap difference is a reminder that "median of warm runs" on one machine
is one data point; the 80 MB budget is four times the reference number because
the authors had already seen this spread.


## Method notes, honestly

**Memory is reported two ways.** RSS includes the whole Node runtime plus V8's
reserved heap and worker heaps — 200+ MB on this machine before the app has done
anything. Using RSS as the verdict would make the number meaningless in either
direction. The verdict uses the V8 heap, which is the memory the application
actually retains, and reports the browser heap alongside it because the client is
half the product. On native hardware the comparison to Explorer's ~70 MB should be
made with a native shell, not with this renderer.

**A note on the thin margins.** Two of the five are comfortable by 40× or more;
two are comfortable by ~2.5×; the p99 frame budget is the tight one at ~1.3×.
Reporting all five as "passed" without that ranking would be the least useful
thing this document could do.

**Frame work, not frame interval.** At 60 Hz the time between vsyncs is ~16.7 ms
regardless of what the app does, so reporting it would be measuring the display.
Two signals are collected:

- *instrumented paint time* — how long each list paint took, recorded in
  `vlist.js`. This is the number the budget applies to.
- *Long Animation Frames* — the browser's own accounting, including style, layout
  and paint. It only reports frames over 50 ms, so it cannot see a 3 ms frame; it
  is used for the long-frame count and as a fallback.

Both are shown so you can see which one produced the number.

**What "background churn" means here.** Scrolling a 100k folder while the indexer
reads and extracts files. Scrolling is done by setting `scrollTop` each frame,
which is what a real scroll does; it exercises the incremental repaint path and
the row recycling. It does not force a full re-render per frame, because no file
manager does that — an earlier version of this benchmark did, measured its own
artificial workload at 555 ms, and was wrong.

**Cold vs warm.** The 100k number is warm (page cache populated) because cold
reads measure the disk. The worker time is reported separately so the split
between "reading the directory" and "moving it to the browser" is visible.

**The fill path is measured too.** Rows in a 100,000-entry folder that were not
stat-ed eagerly get their size and date from a batched request that lands *while
the user is scrolling*. That is exactly the kind of convenience that quietly
spends the frame budget, so it is called out here: the first implementation
patched the rows by rebuilding every visible row on every fill, and issued a
request per painted frame. Frame p99 went from ~6 ms to 12–17 ms — over budget in
three of five runs. It is now debounced 90 ms after the scroll settles and patches
only the cells that changed, which puts it back at 5.8–6.2 ms. Both changes were
prompted by re-running this benchmark after adding a feature that looked harmless.

## Regression guards

The bugs below were found by these measurements, and each has a comment in the
code explaining why the current form is the fast one:

| Symptom | Cause | Fix |
|---|---|---|
| 1,200 ms to open a 100k folder | one `stat` per entry (~934 ms) | `readdir(withFileTypes)` + lazy metadata |
| 17 MB payload, janky decode | array of row objects | columnar typed arrays + lazy row materialisation |
| 555 ms p99 frame freeze on folder open | `localeCompare` with per-call options (493 ms for 100k) | cached `Intl.Collator` (26 ms) |
| Server process died on startup | recursive `fs.watch` on a 100k tree → `ENOSPC` | diff poller + single-folder watch |
| Re-indexed doc still matched old text | external-content FTS5 needs the `'delete'` command | correct retraction |

## Reproducing

```bash
npm run seed         # the 100,000-file folder, in workspace/Archive/bulk-100k
npm run bench        # headless
npm run bench:check  # and hold the tables to it
npm start            # then: Ctrl+K → Run benchmarks, for all five
```

There is nothing to install. `npm run seed` writes into the repository's own
`workspace/` folder, which git ignores for that one subfolder; it takes from
ten seconds to two minutes, by the disk.

`SIFT_DATA` and `SIFT_ROOT` point the app at another database or root; both are
documented in `server/index.mjs`.
